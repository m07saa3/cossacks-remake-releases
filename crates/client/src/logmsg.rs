//! Лента системных сообщений `gLogMessages` — bevy-обвязка (спека
//! `docs/spec/log-messages.md`).
//!
//! Хранилище, тайминги, антидубль и пульс живут в
//! [`client::logic::logmsg`] и проверены тестами без окна; здесь — три вещи:
//!
//! 1. [`tick`] — часы ленты. Время РЕАЛЬНОЕ (`Time::elapsed_secs`, а не тики
//!    сима): на паузе строки продолжают стареть и исчезать, как в оригинале
//!    (`GetCurrentTime`, спека §5 п. 12).
//! 2. [`detect`] — клиентский детектор переходов состояния мира. Событийной
//!    шины в ядре нет (и не будет: `crates/sim` не знает о рендере), поэтому
//!    «здание достроено», «здание потеряно», «улучшение выполнено», «голод» и
//!    «производство заперто» ловятся сравнением снимка мира с прошлым кадром
//!    (спека §8). Единственное, чего сравнением не увидеть, — отличие
//!    «сегмент снесли враги» от «сегмент съел апгрейд ворот»: для него ядро
//!    держит однотиковый флаг `World::gate_finished` и монотонный счётчик
//!    `World::gate_events`, по которому клиент выводит кадровый
//!    [`crate::game::Game::gate_finished`] (кирпич N-C55).
//! 3. [`render`] — восемь строк растрового текста `serif13` слева над нижней
//!    панелью: свежая снизу, старые вверх шагом `fontheight`, тень (+2,+2),
//!    предупреждения пульсируют белым↔красным в общей фазе.
//!
//! Отказы действий (нет денег на постройку, на найм, на апгрейд, на посев)
//! кладёт в ленту [`crate::unitpanel`] — там, где стоят гейты оригинала.
//!
//! С отладочным `Game::push_log` (строка состояния HUD) лента НЕ пересекается:
//! в оригинале ни один приказ игрока строки не порождает, а `push_log` пишет
//! именно приказы и сетевые события разработчику.
//!
//! Чего пока нет (долг записи `client.log-messages`):
//!
//! * тревоги 20…23 — им нужен признак «цель вне кадра камеры»
//!   (`IsObjInFrustum`) и таймер 135 с; захват в ядре есть
//!   (`sim::capture`), кадр — дело клиента.
//! * `nogold`(9), `lowfood`(16), `lowgold`(17) — формулы
//!   `_player_GoldIncomeLessThanConsume` в ядре нет (спека §8).
//! * `unitinfo`(19) — ЛКМ по чужому юниту; хранилище её уже умеет
//!   (одна строка, возраст 5 с), обработчика ввода нет.
//! * `custom`(15) про выходы игроков — тексты сетевых событий пока идут в
//!   отладочный `push_log`.
//! * стрелковые `cantshoot*`(7,8) и `obstaclepreventshot`(3) — боеприпасной
//!   экономики выстрела в ядре ещё нет.
//! * голод В РЕДАКТОРЕ (doprogress.inc:246-252): при `gamemode` не `game` и
//!   не `spectator` оригинал вместо `famine` выдаёт `custom` с НЕ
//!   локализованным латинским литералом `'Famine, but in editor mode your
//!   units wont die'`. У нас режим редактора — тот же матч
//!   ([`crate::editor::EditorRes`]), и эта развилка не сделана: в редакторе
//!   пойдёт обычная строка голода.
//! * `upgradedone`(10) в оригинале стоит под гейтом `not bwall`
//!   (player.script:1671) — апгрейд, применённый к СТЕНЕ, строки не даёт. У
//!   нас недостижимо: апгрейдов на классах стен нет, и `upgrade::apply`
//!   стенам ничего не адресует. Если такие появятся — гейт придётся завести.
//! * `notenoughres`(4) из БЕСКОНЕЧНОГО заказа (doprogressorders.inc:184-198)
//!   не подключён. Сам заказ панель теперь ставит (`Command::Produce` с
//!   отрицательным `amount`, N-C51), но строку эту пишет не клик, а ТИК
//!   здания: бесконечный приказ пытается заплатить каждый раз и жалуется,
//!   когда не может. Провода «событие тика → лента» у нас нет — это долг
//!   ядра, а не панели.
//! * звука выполненного апгрейда (`upgmine` для шахты, иначе `upg` + три
//!   последних символа sid, player.script:1677-1685) у нас нет — это долг
//!   будущего кирпича звука, а не ленты: сама лента звука не издаёт.

use crate::bitfont::{BitFonts, BitText};
use crate::game::{Game, NetRes};
use crate::hudatlas::HudAtlasRes;
use crate::GameEnt;
use bevy::prelude::*;
use client::logic::logmsg::{self, LogId, LogMessages, MAX_MESSAGES, NUM_RESOURCES};
use std::collections::HashSet;

/// `posX` родителя ленты (miscext2.script:1214).
const LEFT_PX: f32 = 4.0;

/// `posY` родителя: нижняя кромка самой свежей строки — на `240·dpiscale` px
/// выше низа экрана (miscext2.script:1214, вывод спеки §3.4).
const BOTTOM_PX: f32 = 240.0;

/// Ширина родителя ленты (miscext2.script:1214).
const WIDTH_PX: f32 = 1000.0;

/// `cFont = gc_font_serif_13` (miscext2.script:1209).
const FONT: &str = "serif13";

/// `GetGUIElementFontHeight('serif13')` без копии игры. Значение — допущение
/// спеки §7 п. 1: `CharHeight + VSpace = 21 + 1`, величина работает шагом строк.
const FALLBACK_LINE_STEP: f32 = 22.0;

/// Смещение тени (miscext2.script:1289).
const SHADOW: Vec2 = Vec2::splat(2.0);

/// Альфа тени у пульсирующего предупреждения (miscext2.script:1287);
/// у спокойной строки тень непрозрачна.
const WARNING_SHADOW_ALPHA: f32 = 0.5;

/// Слой ленты: выше мирового HUD (полоски hp, `-1`) и вровень с панелями, но
/// ниже миникарты (3), палитры редактора (10), подсказки (25) и меню (100) —
/// тот же порядок, что даёт `AddElementToTopByName` оригинала
/// (doinitialize.inc:82-85: лента добавляется рано, значит лежит под всеми,
/// кто добавлен позже).
const LOG_Z: i32 = 1;

/// Запасные имена ресурсов (`gui|restype.1..6`) без копии игры.
const RES_FALLBACK: [&str; NUM_RESOURCES] =
    ["Еда", "Дерево", "Камень", "Золото", "Железо", "Уголь"];

/// Узел одной строки ленты; число — её место снизу вверх, `row − 1`.
#[derive(Component)]
pub struct LogLineNode(usize);

/// Прошлый кадр глазами детектора. Всё, что здесь лежит, — снимок МИРА, а не
/// состояние ленты: пересобирается с нуля при смене стороны или потере мира.
#[derive(Default)]
struct Detector {
    /// Чью сторону наблюдаем (сменилась — детектор с нуля).
    side: Option<u8>,
    /// Базовая линия снята (иначе первый же кадр объявил бы достроенными все
    /// стартовые здания и выполненными все стартовые апгрейды).
    seeded: bool,
    /// Здания, замеченные НЕДОСТРОЕМ, — по ним ловится момент достройки.
    unbuilt: HashSet<sim::BuildingId>,
    /// Живые здания наблюдаемого игрока прошлого кадра, по возрастанию слота, —
    /// по ним ловится потеря (`miscext2.script:4252-4263`). Фундаменты сюда
    /// входят: гейт оригинала — `bbuilding` класса, а не `bbuilt` объекта.
    alive: Vec<sim::BuildingId>,
    /// `gPlayer[pl].upgstate[].done` прошлого кадра.
    upgrades: Vec<String>,
}

impl Detector {
    fn reset(&mut self) {
        self.side = None;
        self.seeded = false;
        self.unbuilt.clear();
        self.alive.clear();
        self.upgrades.clear();
    }
}

/// Лента матча: слоты, часы и детектор.
#[derive(Resource, Default)]
pub struct LogRes {
    msgs: LogMessages,
    /// Реальное время процесса (см. [`tick`]).
    now: f32,
    /// `gui|restype.1..6` — имена ресурсов строки нехватки.
    res_names: [String; NUM_RESOURCES],
    det: Detector,
}

impl LogRes {
    /// Записать строку в ленту (`_misc_ShowLogMessage`).
    pub fn show(&mut self, id: LogId, s1: impl Into<String>, s2: impl Into<String>, dup: bool) {
        self.msgs.show(self.now, id, s1, s2, dup);
    }

    /// «Недостаточно ресурсов: …» по паре (запас, цена). Список собирается по
    /// ресурсам наблюдателя и несёт ПОЛНУЮ цену (спека §3.5).
    pub fn not_enough_res(&mut self, have: &[i64; NUM_RESOURCES], cost: &[i64; NUM_RESOURCES]) {
        let text = logmsg::not_enough_res_text(have, cost, &self.res_names);
        if text.is_empty() {
            return; // хватает на всё — оригинал показал бы пустой список
        }
        self.show(LogId::NotEnoughRes, text, "", false);
    }
}

/// Вход в матч: пустая лента (doinitialize.inc:246-250) и восемь узлов строк.
pub fn setup(mut commands: Commands, atlas: Res<HudAtlasRes>) {
    let mut res = LogRes::default();
    for (k, name) in res.res_names.iter_mut().enumerate() {
        *name = atlas.gui_text(&format!("restype.{}", k + 1), RES_FALLBACK[k]);
    }
    commands.insert_resource(res);
    for i in 0..MAX_MESSAGES {
        commands.spawn((
            GameEnt,
            LogLineNode(i),
            BitText::new(FONT, String::new(), Color::WHITE).with_shadow(SHADOW),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(LEFT_PX),
                bottom: Val::Px(BOTTOM_PX),
                // Ширина строки = ширина родителя ленты (miscext2.script:1214,
                // `GetGUIElementWidth(elmParent)` при создании текста `:1289`).
                // Обрезки по ней нет — глифы абсолютные и рисуются наружу
                // (допущение спеки §7 п. 5, вариант «а»).
                width: Val::Px(WIDTH_PX),
                ..default()
            },
            GlobalZIndex(LOG_Z),
            Visibility::Hidden,
        ));
    }
}

/// Часы ленты: одно место, где берётся реальное время. Идёт ПЕРЕД всеми, кто
/// пишет в ленту, чтобы строки кадра были помечены одним `now`.
pub fn tick(time: Res<Time>, mut log: ResMut<LogRes>) {
    let _s = crate::perfprobe::span("  лента: часы");
    log.now = time.elapsed_secs();
}

/// Детектор событий мира (спека §8). Все строки — только про НАБЛЮДАЕМОГО
/// игрока: про союзников и врагов лента не сообщает ничего (§3.9).
pub fn detect(net: Res<NetRes>, game: Res<Game>, atlas: Res<HudAtlasRes>, mut log: ResMut<LogRes>) {
    let Some(w) = net.world() else {
        log.det.reset();
        return;
    };
    let Some(side) = game.play_side() else {
        log.det.reset();
        return;
    };
    if log.det.side != Some(side) {
        log.det.reset();
        log.det.side = Some(side);
    }

    // Базовая линия: первый кадр мира только запоминает состояние.
    let seeded = log.det.seeded;
    let mut unbuilt = std::mem::take(&mut log.det.unbuilt);
    let alive = my_alive_buildings(&game.buildings, side);
    for b in &game.buildings {
        if !b.alive || b.owner != side {
            continue;
        }
        if !b.built {
            unbuilt.insert(b.id);
            continue;
        }
        // Достроилось то, что мы видели фундаментом (ontagstates.inc:154-166).
        // Стены строку ДАЮТ: `not bwall` там гасит только звук (:146).
        if unbuilt.remove(&b.id) && seeded {
            let sid = game
                .building_sids
                .get(b.class as usize)
                .map(String::as_str)
                .unwrap_or_default();
            let name = atlas.unit_name(sid);
            log.show(LogId::BuildingBuilt, name, "", false);
        }
    }
    // Потеря здания (`_unit_DestroyObj`, miscext2.script:4252-4263):
    // «У Вас потери: %s1%», `ballowdublicates = True` — каждое здание даёт
    // свою строку. Считается ровно то, что БЫЛО моим и живым, а теперь мертво:
    // сменивший хозяина захватом остаётся живым и строки не даёт (у оригинала
    // эта ветка живёт внутри уничтожения объекта, захват в неё не заходит).
    //
    // Гейт `not gbool_gui_gatefinished` (`:4253`) — в кадре, где апгрейд доделал
    // ворота, оригинал молчит про ВСЕ потери зданий, потому что флаг глобальный
    // и живёт весь кадр GUI. У нас так же: [`crate::game::pump`] считает его по
    // счётчику `World::gate_events` ТОЙ ЖЕ копии мира, из которой собран
    // `game.buildings` (кирпич N-C55) — иначе пометка теряется на пропущенном
    // тике. Без гейта три сегмента стены, съеденные постройкой ворот
    // (`sim::wall::construct_gates`), давали бы три ложных «У Вас потери».
    if loss_lines_speak(seeded, game.gate_finished) {
        for id in lost_buildings(&log.det.alive, &game.buildings) {
            let sid = game
                .buildings
                .get(id.index as usize)
                .and_then(|b| game.building_sids.get(b.class as usize))
                .map(String::as_str)
                .unwrap_or_default();
            log.show(LogId::BuildingDestroyed, atlas.unit_name(sid), "", true);
        }
    }
    log.det.alive = alive;
    // Тумбстоуны недостроя не копим: слот умершего фундамента больше не наш.
    unbuilt.retain(|id| log.det.alive.contains(id));
    log.det.unbuilt = unbuilt;

    // Улучшение выполнено (player.script:1667-1675) — с `ballowdublicates`,
    // то есть каждое даёт отдельную строку.
    let done = w.upgrades(side);
    if seeded {
        let fresh: Vec<String> = done
            .iter()
            .filter(|sid| !log.det.upgrades.iter().any(|old| old == *sid))
            .cloned()
            .collect();
        for sid in fresh {
            let name = atlas.upgrade_name(&sid);
            log.show(LogId::UpgradeDone, name, "", true);
        }
    }
    if log.det.upgrades != done {
        log.det.upgrades = done.to_vec();
    }

    // Голод (doprogress.inc:239-244). Условие там ТРОЙНОЕ, и первый конъюнкт —
    // `gProfile.bFamine`, то есть опция матча: без неё строки нет вовсе. У нас
    // `upkeep` взводит `player.famine` независимо от опции (он же кормит бунт
    // и списание), поэтому гейт опции нужен здесь явно — иначе лента кричала
    // бы «ГОЛОД!» в каждом матче без включённого голода. Остальные два
    // конъюнкта (`resconsume[food] > 0` и `res[food] <= 0`) — ровно то, из
    // чего ядро и собирает `player.famine` (upkeep.rs:131-160).
    //
    // Оригинал выдаёт строку вероятностно (~1 кадр из 10), но антидубль
    // омолаживает её до возраста 2 с, поэтому видимый результат — одна строка,
    // висящая всё время голода. Мы зовём каждый кадр: результат тот же, а
    // «повезёт/не повезёт» уходит.
    if seeded && famine_shown(w, side) {
        log.show(LogId::Famine, "", "", false);
    }

    // Производство заперто населением (doprogressorders.inc:172-181). Условие
    // проверяется у приказа, который ЕЩЁ НЕ НАЧАЛСЯ (`bStart`), и в оригинале
    // повторяется каждый тик — значит строка висит, пока очередь заперта.
    if seeded && has_pending_order(w, side) {
        if sim::production::MAX_OBJ_COUNT <= w.alive_count() {
            log.show(LogId::PopulationLimitReached, "", "", false);
        } else if !sim::population::ok(w, side) {
            log.show(LogId::NotEnoughFarms, "", "", false);
        }
    }

    log.det.seeded = true;
}

/// Живые здания игрока в снимке кадра — база детектора потерь. Порядок —
/// порядок слотов мира ([`client::logic::view_buildings`] идёт по индексу),
/// поэтому и строки потерь выходят в детерминированном порядке.
fn my_alive_buildings(buildings: &[client::logic::BuildingView], side: u8) -> Vec<sim::BuildingId> {
    buildings
        .iter()
        .filter(|b| b.alive && b.owner == side)
        .map(|b| b.id)
        .collect()
}

/// Говорит ли лента о потерях зданий в этом кадре: `not
/// gbool_gui_gatefinished` (miscext2.script:4253) плюс наше «детектор засеян»
/// (первый кадр партии сравнивать не с чем). Отдельной функцией — затем, что
/// доставку пометки до кадра чинил кирпич N-C55 и её надо проверять тестом.
fn loss_lines_speak(seeded: bool, gate_finished: bool) -> bool {
    seeded && !gate_finished
}

/// Здания из `prev`, которые к этому кадру УМЕРЛИ. Пропасть из списка живых
/// зданий игрока можно двумя способами, и разводит их живость слота: захват
/// оставляет здание живым под новым хозяином и строки не даёт (ветка
/// `buildingdestroyed` сидит внутри `_unit_DestroyObj`, miscext2.script:4252,
/// куда захват не заходит), смерть гасит `alive`.
fn lost_buildings(
    prev: &[sim::BuildingId],
    buildings: &[client::logic::BuildingView],
) -> Vec<sim::BuildingId> {
    // Слот ищется ПО ИНДЕКСУ (снимок идёт по слотам мира), а не перебором:
    // детектор зовётся каждый кадр, и перебор был бы «мои здания × все здания».
    prev.iter()
        .copied()
        .filter(|id| {
            !buildings
                .get(id.index as usize)
                .is_some_and(|b| b.alive && b.id == *id)
        })
        .collect()
}

/// Гейт строки «ТРЕВОГА! В ВАШЕМ ГОСУДАРСТВЕ ГОЛОД!» (doprogress.inc:239):
/// ОПЦИЯ матча и флаг игрока. Опция обязательна: `player.famine` ядро взводит
/// независимо от неё (он же кормит списание содержания), а строка в оригинале
/// начинается именно с `gProfile.bFamine`.
fn famine_shown(w: &sim::World, side: u8) -> bool {
    w.famine_option() && w.player(side).famine()
}

/// Есть ли у игрока приказ найма, который ещё не тронулся с места
/// (`bStart`, doprogressorders.inc:139): именно на таком оригинал проверяет
/// жильё и общий лимит объектов.
fn has_pending_order(w: &sim::World, side: u8) -> bool {
    w.buildings.iter().any(|b| {
        b.alive && b.built && b.owner == side && b.orders.first().is_some_and(|o| o.progress == 0)
    })
}

/// Отрисовка ленты (`_misc_GUIVisualizeLogMessages`, miscext2.script:1202-1329):
/// раз в кадр, от самой свежей строки к самой старой.
pub fn render(
    mut log: ResMut<LogRes>,
    atlas: Res<HudAtlasRes>,
    fonts: Res<BitFonts>,
    windows: Query<&Window>,
    mut lines: Query<(&LogLineNode, &mut Node, &mut BitText, &mut Visibility)>,
) {
    let now = log.now;
    let drawn = log.msgs.frame(now);
    // `_gui_GetAbsScaleByDPI` (gui.script:157-161): 2 при высоте окна > 1535.
    // Множится ТОЛЬКО отступ 240 — про удвоение шрифта скрипты молчат
    // (спека §7 п. 6), а наши эталоны сняты в 1920×1027, где масштаб 1.
    let dpi = windows
        .single()
        .ok()
        .map_or(1.0, |w| if w.height() > 1535.0 { 2.0 } else { 1.0 });
    let step = {
        let s = fonts.line_step(FONT);
        if s > 0.0 {
            s
        } else {
            FALLBACK_LINE_STEP
        }
    };
    let pulse = logmsg::warning_rgb(now);

    for (node, mut style, mut text, mut vis) in &mut lines {
        let Some(line) = drawn.iter().find(|l| l.row == node.0 + 1) else {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        };
        // Смещение от якоря — `−enum·fontheight`: свежая строка (row = 1)
        // сидит нижней кромкой ровно на отметке 240.
        let bottom = Val::Px(BOTTOM_PX * dpi + (line.row - 1) as f32 * step);
        if style.bottom != bottom {
            style.bottom = bottom;
        }
        if style.height != Val::Px(step) {
            style.height = Val::Px(step);
        }
        let (table, key) = line.id.locale();
        let template = atlas.table_text(table, key, line.id.fallback_ru());
        let want = logmsg::format_text(&template, line.id, &line.s1, &line.s2);
        if text.text != want {
            text.text = want;
        }
        let (rgb, shadow_a) = if line.warning {
            (pulse, WARNING_SHADOW_ALPHA)
        } else {
            ([1.0, 1.0, 1.0], 1.0)
        };
        let color = Color::srgba(rgb[0], rgb[1], rgb[2], line.alpha);
        if text.color != color {
            text.color = color;
        }
        let shadow = Color::srgba(0.0, 0.0, 0.0, line.alpha * shadow_a);
        if text.shadow_color != shadow {
            text.shadow_color = shadow;
        }
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::building::USAGE_HARDWALL;
    use sim::class::USAGE_PEASANT;
    use sim::{BuildingClass, Command, Footprint, Map, UpgradeDef, World};

    /// Каменная стена `eurswa` (unit.script:2258-2265) — ровно та же фикстура,
    /// на которой ядро проверяет ворота (`crates/sim/tests/walls.rs`).
    fn stone_wall() -> BuildingClass {
        let mut c = BuildingClass::simple("eurswa", 50_000, Footprint::rect(2, 2));
        c.usage = USAGE_HARDWALL;
        c.bwall = true;
        c.price = [0, 0, 50, 0, 0, 0];
        c.buildtime = 288;
        c
    }

    /// Ворота `eursga` — цель апгрейда стены.
    fn gate() -> BuildingClass {
        let mask = ["100001".to_string(), "100001".to_string()];
        let mut c = BuildingClass::simple("eursga", 32_000, Footprint::from_mask(&mask));
        c.usage = USAGE_HARDWALL;
        c.bwall = true;
        c.bgate = true;
        c.gate_variation = 14;
        c.price = [0, 0, 50, 0, 0, 0];
        c.buildtime = 288;
        c
    }

    /// `eurswa.1` — «построить ворота» (country.script:3969), один кадр работы.
    fn gate_upgrade() -> UpgradeDef {
        UpgradeDef {
            cid: 0,
            sid: "eurswa.1".into(),
            place: "eurswa".into(),
            level: 2,
            itype: sim::nation::upg_type::SINGLE_BUILDGATE,
            value: 5,
            enabled: true,
            time_frames: 1,
            x: 0,
            y: 0,
            price: [0, 0, 500, 0, 0, 0],
            individual: true,
            requirements: Vec::new(),
            links: Vec::new(),
        }
    }

    /// Мир с тремя достроенными сегментами стены игрока 0 в ряд — заготовка
    /// под апгрейд ворот.
    fn gate_world() -> World {
        let mut peasant = sim::scenario::m1_classes().remove(0);
        peasant.sid = "peaaus".into();
        peasant.usage = USAGE_PEASANT;
        peasant.weapon = None;
        let mut w = World::new(7, Map::open(48, 48), vec![peasant])
            .with_building_classes(vec![stone_wall(), gate()])
            .with_upgrades(vec![gate_upgrade()]);
        w.set_resources(0, [1_000_000; NUM_RESOURCES]);
        w.step(&[Command::BuildWall {
            owner: 0,
            class: 0,
            vertices: vec![(20, 20), (22, 20)],
            builders: Vec::new(),
        }]);
        // Достраиваем разом, минуя крестьян: апгрейд ворот требует трёх
        // ГОТОВЫХ сегментов (misc.script:4007).
        for i in 0..w.buildings.len() {
            if w.buildings[i].alive {
                w.buildings[i].hp = w.building_classes[w.buildings[i].class as usize].maxhp;
            }
        }
        w.step(&[]);
        w
    }

    /// Кирпич N-C11d: три сегмента, съеденные апгрейдом ворот, не должны дать
    /// «У Вас потери». Детектор ленты видит ровно исчезновение зданий, и
    /// отличает снос ради ворот от гибели только флаг ядра
    /// `World::gate_finished` (`gbool_gui_gatefinished`, miscext2.script:4253).
    #[test]
    fn gate_upgrade_eats_the_wall_silently() {
        let mut w = gate_world();
        let before = my_alive_buildings(&client::logic::view_buildings(&w), 0);
        assert_eq!(before.len(), 3, "три готовых сегмента");
        assert!(!w.gate_finished, "обычный тик не помечен");

        let mid = w.walls[0].cells[1].building.unwrap();
        w.step(&[Command::Upgrade {
            buildings: vec![mid],
            upgrade: 0,
        }]);
        let after = client::logic::view_buildings(&w);
        // Апгрейд длится один кадр: ворота встают в тот же тик, сегменты гибнут.
        let lost = lost_buildings(&before, &after);
        assert_eq!(lost.len(), 3, "исчезли все три сегмента");
        assert_eq!(
            after.iter().filter(|b| b.alive).count(),
            1,
            "остались одни ворота"
        );
        // Ровно этот тик помечен — кадр, в котором детектор увидит потерю,
        // молчит (гейт стои́т в `detect`).
        assert!(w.gate_finished, "тик сноса помечен ядром");

        // Следующий тик уже не помечен: настоящая потеря после ворот заговорит.
        w.step(&[]);
        assert!(!w.gate_finished, "флаг живёт один тик");
    }

    /// **Кирпич N-C55, ключевой тест.** Пометка обязана пережить пропуск тика
    /// каналом мира: кадр сравнивает КОПИИ мира, а копия доезжает не с каждого
    /// тика (буфер темпа `logic::pacing`, догон `budget = 2`, `CatchingUp`).
    /// Сценарий спеки §9 п.5: два тика подряд — в первом апгрейд доделал
    /// ворота, второй обычный, — а снимок берётся ОДИН, после второго.
    /// Однотиковый `World::gate_finished` к этому мигу уже погас (проверяем
    /// прямо), молчание держит монотонный `World::gate_events`. Заодно §9 п.3:
    /// на таком кадре ноль строк ленты, ноль заявок `deathbld` и ноль взрывов
    /// у трёх каменных сегментов.
    #[test]
    fn gate_mark_survives_a_skipped_tick() {
        let mut w = gate_world();
        let before_views = client::logic::view_buildings(&w);
        let before = my_alive_buildings(&before_views, 0);
        let events_before = w.gate_events;
        assert_eq!(before.len(), 3, "три готовых сегмента");

        let mid = w.walls[0].cells[1].building.unwrap();
        w.step(&[Command::Upgrade {
            buildings: vec![mid],
            upgrade: 0,
        }]);
        // Кадр этого тика НЕ видел: копия мира до него не доехала.
        w.step(&[]);
        let after = client::logic::view_buildings(&w);
        assert!(!w.gate_finished, "булев погас на втором тике");

        let gate = client::logic::worldfx::gate_frame(events_before, w.gate_events);
        assert!(gate, "пометка доехала счётчиком, а не булевым");
        assert_eq!(
            lost_buildings(&before, &after).len(),
            3,
            "кадр всё равно видит исчезновение трёх сегментов"
        );
        // Лента: гейт `not gbool_gui_gatefinished` (miscext2.script:4253).
        assert!(
            !loss_lines_speak(true, gate),
            "ни одной строки «У Вас потери»"
        );
        // Звук: `ontagstates.inc:84` — молчат ВСЕ здания кадра.
        let usages: Vec<i64> = w.building_classes.iter().map(|c| c.usage).collect();
        let mut cues = Vec::new();
        client::logic::worldfx::building_death_cues(
            &before_views,
            &after,
            &usages,
            gate,
            &mut cues,
        );
        assert!(cues.is_empty(), "ни одной заявки deathbld");
        // Обломки: `unit.script:11429` — гейт уже, только `hardwall`.
        for id in lost_buildings(&before, &after) {
            let v = &before_views[id.index as usize];
            let usage = usages[v.class as usize];
            assert_eq!(usage, USAGE_HARDWALL, "сегменты — каменная стена");
            assert!(
                !client::logic::worldfx::explodes(true, 1.0, usage, gate),
                "съеденный апгрейдом сегмент не взрывается"
            );
        }
    }

    /// Оборотная сторона того же счётчика (спека §9 п.6): молчание живёт ровно
    /// один кадр. Пока `gate_events` не меняется, гейт закрыт, и настоящая
    /// потеря после ворот заговорит — иначе «починка» просто глушила бы ленту
    /// навсегда.
    #[test]
    fn counter_stops_silencing_once_it_stops_growing() {
        let mut w = gate_world();
        let mid = w.walls[0].cells[1].building.unwrap();
        let events_before = w.gate_events;
        w.step(&[Command::Upgrade {
            buildings: vec![mid],
            upgrade: 0,
        }]);
        let events_gate = w.gate_events;
        assert!(client::logic::worldfx::gate_frame(
            events_before,
            events_gate
        ));
        // Следующая пара копий мира: ворота больше не достраивались.
        w.step(&[]);
        w.step(&[]);
        assert!(
            !client::logic::worldfx::gate_frame(events_gate, w.gate_events),
            "счётчик не растёт — кадр снова говорит про потери"
        );
    }

    /// Пропасть из списка живых зданий игрока можно и без гибели: захват меняет
    /// хозяина, а объект жив — строки быть не должно (`buildingdestroyed` сидит
    /// внутри `_unit_DestroyObj`, miscext2.script:4252).
    #[test]
    fn capture_is_not_a_loss_but_death_is() {
        let w = gate_world();
        let before = my_alive_buildings(&client::logic::view_buildings(&w), 0);
        assert_eq!(before.len(), 3);

        let mut captured = client::logic::view_buildings(&w);
        captured[1].owner = 1; // тот же слот, живой, чужой
        assert!(
            lost_buildings(&before, &captured).is_empty(),
            "захват потерей не считается"
        );

        let mut killed = client::logic::view_buildings(&w);
        killed[1].alive = false;
        assert_eq!(
            lost_buildings(&before, &killed),
            vec![before[1]],
            "смерть слота — потеря, и ровно одна"
        );
    }

    /// Раскладка строк: свежая на отметке 240, старые выше шагом `fontheight`.
    /// Проверяется та же формула, что и в [`render`].
    fn bottom_of(row: usize, step: f32, dpi: f32) -> f32 {
        BOTTOM_PX * dpi + (row - 1) as f32 * step
    }

    #[test]
    fn line_layout_grows_upwards() {
        assert_eq!(bottom_of(1, FALLBACK_LINE_STEP, 1.0), 240.0);
        assert_eq!(bottom_of(2, FALLBACK_LINE_STEP, 1.0), 262.0);
        assert_eq!(bottom_of(8, FALLBACK_LINE_STEP, 1.0), 394.0);
        // Восемь строк занимают 154 px над отметкой — лента не лезет ни в
        // нижнюю панель, ни в резерв чата (20 + 9·22 px, спека §3.4).
        assert!(bottom_of(8, FALLBACK_LINE_STEP, 1.0) - BOTTOM_PX < 20.0 + 9.0 * 22.0);
        // dpiscale = 2 удваивает только отступ.
        assert_eq!(bottom_of(1, FALLBACK_LINE_STEP, 2.0), 480.0);
    }

    /// Строка нехватки собирается по именам локали, а пустой список (хватает
    /// на всё) строки не даёт.
    #[test]
    fn not_enough_res_uses_locale_names() {
        let mut log = LogRes::default();
        for (k, name) in log.res_names.iter_mut().enumerate() {
            *name = RES_FALLBACK[k].to_string();
        }
        log.not_enough_res(&[0; NUM_RESOURCES], &[0, 100, 200, 0, 0, 0]);
        assert_eq!(log.msgs.count(), 1);
        assert_eq!(log.msgs.slot(0).s1, "Дерево - 100. Камень - 200");
        assert_eq!(log.msgs.slot(0).id, Some(LogId::NotEnoughRes));
        // Хватает — молчим.
        log.not_enough_res(&[500; NUM_RESOURCES], &[0, 100, 200, 0, 0, 0]);
        assert_eq!(log.msgs.count(), 1);
    }

    /// Строка голода идёт только при ВКЛЮЧЁННОЙ опции матча
    /// (`gProfile.bFamine`, doprogress.inc:239). Флаг `player.famine` ядро
    /// взводит и без опции — на нём висит списание содержания, — поэтому без
    /// этого гейта лента кричала бы «ГОЛОД!» в каждом матче с пустым складом.
    #[test]
    fn famine_line_needs_the_match_option() {
        let classes = sim::scenario::m1_classes();
        let mut w = sim::World::new(1, sim::Map::open(64, 64), classes);
        // Рамка матча объявляется БЕЗ занятых слотов: содержание считается
        // всем (гейт только на песочницу, upkeep.rs:104), а живость слотов
        // пересчитывается лишь у `present` — иначе пикинёр без ратуши тут же
        // объявляется проигравшим, и победа зачищает войска (victory.rs:124-
        // 190), после чего расход еды считать не с кого.
        w.start_match(&[]);
        w.spawn(0, 0, sim::Map::tile_center(2, 2));
        w.set_resources(0, [0; NUM_RESOURCES]);
        // Расход еды копится знаменателем 2 000 000 по 160·30 за тик: флаг
        // взводится примерно на 417-м тике (upkeep.rs:120-145).
        for _ in 0..600 {
            w.step(&[]);
            if w.player(0).famine() {
                break;
            }
        }
        assert_eq!(w.tick, 417, "флаг встал ровно на расчётном тике");
        assert!(w.player(0).famine(), "ядро взвело флаг голода");
        assert!(!w.famine_option(), "опция по умолчанию выключена");
        assert!(!famine_shown(&w, 0), "без опции матча строки нет");
        w.set_famine_option(true);
        assert!(famine_shown(&w, 0), "с опцией — есть");
    }

    /// Часы ленты реальные: одинаковый `now` у двух записей подряд, а повтор
    /// той же тройки второй строки не создаёт.
    #[test]
    fn show_uses_ribbon_clock() {
        let mut log = LogRes {
            now: 12.0,
            ..Default::default()
        };
        log.show(LogId::BuildingBuilt, "Казарма", "", false);
        log.show(LogId::BuildingBuilt, "Казарма", "", false);
        assert_eq!(log.msgs.count(), 1);
        assert_eq!(log.msgs.slot(0).time, 12.0);
        log.show(LogId::BuildingBuilt, "Кузница", "", false);
        assert_eq!(log.msgs.count(), 2);
    }
}
