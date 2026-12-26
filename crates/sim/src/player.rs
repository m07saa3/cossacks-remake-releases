//! Состояние ИГРОКА, которого нет ни у юнита, ни у здания: эффективность
//! добычи, живучесть поля, накопитель дохода шахт и дерево апгрейдов.
//!
//! Реверс (пути от `data\` Steam-копии; спеки — `docs/spec/mines-fields.md`
//! §6.3 и `docs/spec/upgrades.md` §3.6):
//!
//! * `gPlayer[pl].resefficiency[cid][res]` стартует со 100 у всех наций и
//!   ресурсов (player.script:107-109) и растёт апгрейдами `effect*`
//!   (player.script:1812-1828); добыча = `portion * eff div 100`
//!   (unit.script:9557-9561);
//! * `gPlayer[pl].fieldlife` стартует с 0 (player.script:110), растёт
//!   апгрейдами `fieldlifeperc` (player.script:1830-1831) и задаёт расход
//!   запаса поля за удар (onaclanimationreachedwork.inc:24);
//! * `gPlayer[pl].bgeology` (player.script:120) — апгрейд `<csid>aca.22`
//!   рисует месторождения на миникарте (misc.script:1095-1112). На добычу не
//!   влияет: в ядре это чистый флаг для клиента;
//! * `counter.resincome[i]` — сумма `produce` шахт по числу сидящих внутри
//!   крестьян (unit.script:3028-3029). У нас НЕ поле состояния: считается
//!   проходом по зданиям ([`crate::mine::income`]) — тем же приёмом, что
//!   `population::farm` и `access::art_limit`. Полем осталось только то, что
//!   пересчитать нельзя, — остаток `resincomeremains[i]` (player.script:263);
//! * `upgstate[cid][i]` — три независимых флага `done`/`enabled`/`inprogress`
//!   (dmscript.global:1790-1799). Хранятся как отсортированные списки sid:
//!   `Vec`, а не множество, потому что итерация обязана быть детерминированной.
//!
//! Дипломатия (`team` и `enemyplmask`) живёт здесь же, но само правило
//! раскладки вынесено в чистую функцию [`setup_teams`] — разбор и решения
//! пакета Ф3 в `docs/design/f3-teams.md`.
//!
//! # Одна нация на игрока
//!
//! В оригинале `resefficiency` и `upgstate` двумерны — `[cid][…]`: захватив
//! чужую постройку, игрок качает ВТОРОЕ дерево апгрейдов, чужой нации
//! (classes.script:3718). В ядре нация игрока одна (нации — справочник, а не
//! состояние мира), поэтому индекс `cid` опущен. Расхождение проявляется
//! только при захвате зданий чужой нации — механики захвата в ядре нет.

use crate::class::NUM_RESOURCES;
use crate::world::MAX_PLAYERS;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// База `resefficiency` — 100 % (player.script:107-109).
pub const EFFICIENCY_BASE: i32 = 100;

/// Единица для serde-дефолта множителей (`Fx` не Default-единица).
pub(crate) fn fx_one_pub() -> crate::fx::Fx {
    crate::fx::Fx::ONE
}

/// Слот игрока-наёмника: `gc_player_mercenaryind = gc_MaxPlayerCount-1`
/// (dmscript.global:776) — последний из двенадцати. Сам псевдоигрок (куда
/// уходят взбунтовавшиеся наёмники) в ядре не заведён; здесь он нужен только
/// потому, что расстановка масок кладёт его бит всем остальным.
pub const MERCENARY: u8 = (MAX_PLAYERS - 1) as u8;

/// Знаменатель накопителя дохода: `speed = 256/1.024 = 250`
/// (player.script:251) при `mult = 100` (player.script:250) даёт целый
/// знаменатель 250 × 100 = 25000 на «остаток в сотых».
pub(crate) const INCOME_SPEED: i64 = 250;
/// `mult` накопителя (player.script:250) — остаток хранится в сотых.
pub(crate) const REMAINS_MULT: i64 = 100;

/// Состояние игрока. Всё поле — часть [`crate::World`], снапшота и state-hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerState {
    /// Нация игрока (cid, `data::nation::COUNTRY_SIDS`). Дерево апгрейдов
    /// адресуется ею: `gPlayer[pl].upgstate[cid]` (classes.script:3718).
    /// По умолчанию 0 (aus) — как и в лобби оригинала, где слот стартует с
    /// первой нации.
    pub nation: u8,
    /// `gPlayer[pl].team` ПОСЛЕ перенумерации `_player_SetupTeams`
    /// (player.script:2141-2173): 1..12, ноль означает «ещё не расставлено».
    /// Читать — [`PlayerState::team`], ставить — только [`setup_teams`]:
    /// команда и маска обязаны меняться вместе.
    team: u8,
    /// `gPlayer[pl].enemyplmask` (classes.script:3689) — битовая маска врагов,
    /// бит j = «игрок j мне враг». Двенадцать слотов, поэтому `u16`, а не
    /// `u8` оригинала (`Integer` там 32-битный). Предикат — [`World::is_enemy`].
    ///
    /// [`World::is_enemy`]: crate::World::is_enemy
    enemy_mask: u16,
    /// `resefficiency[res]`, проценты; база 100.
    pub res_efficiency: [i32; NUM_RESOURCES],
    /// `fieldlife`, проценты; база 0.
    pub field_life: i32,
    /// `bgeology` — месторождения видны на миникарте (клиентский флаг).
    pub geology: bool,
    /// `gPlayer[pl].bballoon` (classes.script:3694) — у игрока исследован
    /// МОНГОЛЬФЬЕР (`<csid>aca.25`, тип `gc_upg_type_balloon = 21`,
    /// country.script:3621, player.script:1910-1911).
    ///
    /// В ядре это ЧИСТЫЙ ФЛАГ: единственное, на что он влияет у оригинала, —
    /// туман войны (`_player_UpdateFOW`: `bballoon` ⇒ `bFOW := False`,
    /// player.script:456-457), то есть клиентский слой. Живёт он всё равно
    /// здесь, потому что состояние клиента не имеет права расходиться у
    /// разных узлов (CLAUDE.md, п. 4), а само исследование — часть симуляции.
    ///
    /// Чего в ядре НЕТ: (а) сам объект-шар `_misc_CreateBalloon`
    /// (misc.script:5087-5153) — декорация игрока `gc_playerind_misc`,
    /// создаётся только на сервере/оффлайне; (б) «поделиться туманом с
    /// союзником» (player.script:1918-1925) — оригинал ставит `bballoon`
    /// ЛОКАЛЬНОМУ игроку (`GetPlayerIndexInterfaceIO`), то есть решение
    /// зависит от того, за кого сидит узел, и в снапшот попадать не может;
    /// клиент читает флаги союзников сам. Разбор — docs/design/statistics.md.
    #[serde(default)]
    pub(crate) balloon: bool,
    /// `counter.resincomeremains[i]` — недоначисленное, в СОТЫХ единицы
    /// ресурса (player.script:263).
    pub(crate) income_remains: [i64; NUM_RESOURCES],
    /// `upgstate[i].done` — выполненные апгрейды, sid по возрастанию.
    pub(crate) done: Vec<String>,
    /// `upgstate[cid][i].timedone` (player.script:1699-1703). Индекс в
    /// World::upgrade_defs различает одинаковые sid разных наций. Служебная
    /// отметка done без применения улучшения сюда не попадает.
    pub(crate) upgrade_done_ticks: BTreeMap<u16, u64>,
    /// `upgstate[cid][i].enabled`, взведённый связью (player.script:1996).
    /// Отсортированные индексы в World::upgrade_defs различают общие sid
    /// разных наций. Начальная доступность хранится в самом определении.
    pub(crate) enabled: Vec<u16>,
    /// `upgstate[i].inprogress` (unit.script:10302) — апгрейд уже заказан.
    pub(crate) in_progress: Vec<String>,
    /// Общий `timestart` по индексу улучшения (unit.script:10302-10303).
    /// При параллельных индивидуальных заказах хранится время последнего.
    pub(crate) upgrade_start_ticks: BTreeMap<u16, u64>,
    /// `gPlayer[pl].objbase[cid][id]` — ПОКЛАССОВЫЕ статы игрока
    /// (player.script:1732-1983). Разрежённо: запись заводится первым
    /// апгрейдом, который класс задел. Порядок — по ключу
    /// ([`crate::upgrade::ObjBaseMod::key`]), поиск двоичный: детерминизм.
    #[serde(default)]
    pub(crate) obj_base: Vec<crate::upgrade::ObjBaseMod>,
    /// Цены найма после исследования в захваченной академии.
    /// Ключ — (cid академии, класс юнита), player.script:1833–1843.
    pub(crate) foreign_unit_prices: BTreeMap<(u8, u16), [i64; NUM_RESOURCES]>,
    // ---- рамка матча (пакет Я7, docs/design/ya7-victory.md) -------------
    /// `gMap.players[i].bexists` — слот ЗАНЯТ играющей стороной
    /// (`initmapgen.inc:102, 134`). Ставит [`World::start_match`]; у
    /// спектатора и пустого слота остаётся `false`, и такой слот не влияет
    /// ни на шаг 1 проверки конца матча, ни на добивание (гейт
    /// `bai or bhuman`, progress.inc:124).
    ///
    /// [`World::start_match`]: crate::World::start_match
    #[serde(default)]
    pub(crate) present: bool,
    /// `gPlayer[i].bexists` — «игрок В ИГРЕ». Пересчитывается редко (раз в
    /// 8 или 24 с), правило — [`crate::victory::compute_in_game`].
    #[serde(default)]
    pub(crate) in_game: bool,
    /// `gMap.players[i].bleave` — игрок сдался или ушёл. Мгновенно выводит
    /// его из шага 2 `_misc_CheckEndGame`, поэтому противник получает победу
    /// сразу, не дожидаясь гибели армии (спека §7.2).
    #[serde(default)]
    pub(crate) left: bool,
    /// `gPlayer[i].victorystate` (dmscript.global:777-779).
    #[serde(default)]
    pub(crate) victory: crate::victory::Victory,
    /// `gPlayer[i].victorystategametime` — тик, на котором итог зафиксирован
    /// ПЕРВЫЙ раз и больше не меняется (progress.inc:131-132). У оригинала
    /// сторожевое значение — ноль игрового времени; у нас `None`, потому что
    /// нулевой тик — законный момент.
    #[serde(default)]
    pub(crate) victory_tick: Option<u64>,
    /// `gPlayer[i].lastcheckexists` — тик СЛЕДУЮЩЕЙ проверки живости
    /// (player.script:138, progress.inc:56-61).
    #[serde(default)]
    pub(crate) next_check: u64,
    // ---- статистика партии (пакет sim.statistics) -----------------------
    /// `gPlayer[i].stat` — двенадцать счётчиков `TPlayerStatistics`
    /// (classes.script:3445-3468). Инкременты — [`crate::stats`].
    #[serde(default)]
    pub(crate) stat: crate::stats::Statistics,
    /// `gPlayer[i].counter.scores` — ЖИВОЙ счётчик очков (classes.script:3600).
    /// Формально это не часть `TPlayerStatistics`, но график `stat.scores`
    /// семплирует именно его (nothing.inc:737), поэтому без него не собрать
    /// двенадцатое поле. Растёт при появлении объекта и за убийство чужого,
    /// падает при потере, снизу клипается нулём (unit.script:3949-3950).
    #[serde(default)]
    pub(crate) scores: i64,
    // ---- содержание, голод, бунт (пакет «Ядро-2», docs/design/m5-economy-frame.md)
    /// `counter.resconsumeremains[i]` — недосписанное содержание, БЛИЗНЕЦ
    /// [`PlayerState::income_remains`], но со своим знаменателем
    /// `CONSUME_SPEED * REMAINS_MULT = 2 000 000` (player.script:281-282, 314).
    /// Само `resconsume` полем НЕ хранится — считается проходом по объектам
    /// ([`crate::upkeep::consume`]), как `resincome` и `farm`.
    #[serde(default)]
    pub(crate) consume_remains: [i64; NUM_RESOURCES],
    /// `gPlayer[i].bfamine` (classes.script:3695) — казна не потянула еду.
    /// ПОЛЕ, а не предикат «еда == 0»: оригинал взводит флаг только на
    /// переполнении накопителя (player.script:304), и между «еда кончилась» и
    /// «флаг взведён» проходит до 20.8 с у маленькой армии (спека §4.3).
    #[serde(default)]
    pub(crate) famine: bool,
    /// `gPlayer[i].brebellion` (classes.script:3696) — казна не потянула
    /// золото ПРИ отрицательном балансе (`resconsume[gold] > resincome[gold]`,
    /// player.script:306-309). Наёмники такого игрока уходят к слоту 11.
    #[serde(default)]
    pub(crate) rebellion: bool,
    // ---- ИИ противника (пакет «Ядро-4», docs/design/m5-ai-topology.md) ----
    /// `gMap.players[i].bai` (initmapgen.inc) — за слотом играет БОТ. Гейтит
    /// весь заход ИИ ([`crate::ai::run`]): у не-бота ИИ не исполняется, поэтому
    /// в голден-сценариях (ботов нет) [`PlayerState::ai`] остаётся пустым.
    #[serde(default)]
    pub(crate) bot: bool,
    /// `gPlayer[i].difficulty` (-1..4) — сложность ЭТОГО слота: у бота его
    /// уровень из лобби, у человека — сложность матча
    /// (`if bai then aidifficulty else maxpldifficulty`, initmapgen.inc:131-133).
    /// От неё зависят пороги голодной смерти и бунта наёмника
    /// ([`crate::upkeep`]), то есть число обращений к ГПСЧ — поэтому поле
    /// лежит в снапшоте и в state-hash.
    ///
    /// До этой задачи сложность была ОДНА на партию ([`crate::World::difficulty`]);
    /// она осталась как значение по умолчанию для людей и как настройка реплея.
    #[serde(default = "default_player_difficulty")]
    pub(crate) difficulty: i8,
    /// `gPlayer[i].aiData` — состояние ИИ (свои армии). Часть [`crate::World`],
    /// снапшота и state-hash (CLAUDE.md п. 4): переигровка ИИ обязана
    /// воспроизводиться бит-в-бит. Чужие кластеры сюда НЕ входят — они
    /// пересчитываются без кэша ([`crate::army::enemy_clusters`]).
    #[serde(default)]
    pub(crate) ai: crate::ai::AiState,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            nation: 0,
            // `_player_Init` тоже начинает с `team := 0` (player.script:117);
            // боевые значения кладёт [`setup_teams`], как в оригинале их
            // кладёт расстановка при старте карты. Маска нулевая осознанно:
            // см. «Мёртвая константа 255» в docs/design/f3-teams.md.
            team: 0,
            enemy_mask: 0,
            res_efficiency: [EFFICIENCY_BASE; NUM_RESOURCES],
            field_life: 0,
            geology: false,
            // `player.bballoon := False` (player.script:121).
            balloon: false,
            income_remains: [0; NUM_RESOURCES],
            done: Vec::new(),
            upgrade_done_ticks: BTreeMap::new(),
            enabled: Vec::new(),
            in_progress: Vec::new(),
            upgrade_start_ticks: BTreeMap::new(),
            // `objbase` игрока — копия базовых статов нации: пока апгрейд
            // класса не задел, читается сам класс.
            obj_base: Vec::new(),
            foreign_unit_prices: BTreeMap::new(),
            // `_player_Init`: `bexists := False`, `victorystate := none`,
            // `victorystategametime := 0` (player.script:111-119). Слот
            // становится играющим только в [`World::start_match`], как в
            // оригинале — в `initmapgen.inc:102`.
            present: false,
            in_game: false,
            left: false,
            victory: crate::victory::Victory::None,
            victory_tick: None,
            next_check: 0,
            // `_player_ResetPlayerStatistics` (player.script:16-38) обнуляет
            // все двенадцать полей и оба списка.
            stat: crate::stats::Statistics::default(),
            // `counter.scores := 0` (player.script:113).
            scores: 0,
            // `resconsumeremains` обнуляется в `_player_Init`
            // (player.script:100-106), флаги голода/бунта — `False`
            // (player.script:122-123).
            consume_remains: [0; NUM_RESOURCES],
            famine: false,
            rebellion: false,
            bot: false,
            difficulty: default_player_difficulty(),
            ai: crate::ai::AiState::default(),
        }
    }
}

/// Сложность слота по умолчанию — `normal` (1), та же величина, что у
/// [`crate::World::difficulty`]: у свежего мира людей больше, чем ботов.
fn default_player_difficulty() -> i8 {
    1
}

/// Вставить sid в отсортированный список; `false` — он там уже есть.
pub(crate) fn insert_sorted(list: &mut Vec<String>, sid: &str) -> bool {
    match list.binary_search_by(|s| s.as_str().cmp(sid)) {
        Ok(_) => false,
        Err(i) => {
            list.insert(i, sid.to_string());
            true
        }
    }
}

/// Убрать sid из отсортированного списка; `false` — его там не было.
pub(crate) fn remove_sorted(list: &mut Vec<String>, sid: &str) -> bool {
    match list.binary_search_by(|s| s.as_str().cmp(sid)) {
        Ok(i) => {
            list.remove(i);
            true
        }
        Err(_) => false,
    }
}

pub(crate) fn contains_sorted(list: &[String], sid: &str) -> bool {
    list.binary_search_by(|s| s.as_str().cmp(sid)).is_ok()
}

impl PlayerState {
    /// `gPlayer[pl].team` — 1..12 после расстановки, 0 до неё.
    pub fn team(&self) -> u8 {
        self.team
    }

    /// `gPlayer[pl].enemyplmask` целиком (для клиента и отладки; предикат —
    /// [`PlayerState::is_enemy`]).
    pub fn enemy_mask(&self) -> u16 {
        self.enemy_mask
    }

    /// «Игрок `other` — мой враг»: `enemyplmask and myplmask(other) <> 0`
    /// (канон предиката — unit.script:4940, он же 4812, control.script:225,
    /// gui.script:3460, miscext2.script:480). `myplmask = 1 shl id`
    /// (player.script:116), поэтому проверка — один бит.
    ///
    /// Слот вне 0..[`MAX_PLAYERS`] прижимается к последнему — то же правило,
    /// что у [`World::player`]; в матче такой владелец не появляется.
    ///
    /// [`World::player`]: crate::World::player
    pub fn is_enemy(&self, other: u8) -> bool {
        self.enemy_mask & (1u16 << slot(other)) != 0
    }

    // ---- рамка матча ---------------------------------------------------

    /// `gMap.players[i].bexists` — за слотом стоит играющая сторона.
    /// Пустой слот и спектатор — `false`.
    pub fn present(&self) -> bool {
        self.present
    }

    /// `gPlayer[i].bexists` — игрок ещё в игре. Пересчитывается редко
    /// (раз в 8 с у живого, раз в 24 с у мёртвого), поэтому «потерял
    /// последний объект» и «помечен проигравшим» — РАЗНЫЕ моменты, между
    /// ними до 480 тиков (спека §14.2).
    pub fn in_game(&self) -> bool {
        self.in_game
    }

    /// `gMap.players[i].bleave` — сдался или ушёл.
    pub fn left(&self) -> bool {
        self.left
    }

    /// `gPlayer[i].victorystate` — итог партии для этого игрока.
    pub fn victory(&self) -> crate::victory::Victory {
        self.victory
    }

    /// Тик, на котором итог зафиксирован (`victorystategametime`).
    pub fn victory_tick(&self) -> Option<u64> {
        self.victory_tick
    }

    /// Тик следующей проверки живости (`lastcheckexists`) — для тестов и
    /// отладки: наблюдаемым он становится только через момент поражения.
    pub fn next_check(&self) -> u64 {
        self.next_check
    }

    // ---- статистика и монгольфьер ---------------------------------------

    /// `gPlayer[i].stat` — счётчики партии для экрана итогов и тестов.
    pub fn stat(&self) -> &crate::stats::Statistics {
        &self.stat
    }

    pub(crate) fn stat_mut(&mut self) -> &mut crate::stats::Statistics {
        &mut self.stat
    }

    /// `gPlayer[i].counter.scores` — текущие очки игрока.
    pub fn scores(&self) -> i64 {
        self.scores
    }

    /// `gPlayer[i].bfamine` — казне не хватает еды (для HUD и тестов).
    pub fn famine(&self) -> bool {
        self.famine
    }

    /// `gPlayer[i].brebellion` — казне не хватает золота при отрицательном
    /// балансе (для HUD и тестов).
    pub fn rebellion(&self) -> bool {
        self.rebellion
    }

    /// `gPlayer[i].bai` — за слотом играет бот.
    pub fn is_bot(&self) -> bool {
        self.bot
    }

    /// `gPlayer[i].difficulty` (-1..4) — сложность слота: уровень бота либо
    /// сложность матча у человека.
    pub fn difficulty(&self) -> i8 {
        self.difficulty
    }

    /// Состояние ИИ (свои армии) — для тестов и отладки.
    pub fn ai(&self) -> &crate::ai::AiState {
        &self.ai
    }

    /// `gPlayer[i].bballoon` — монгольфьер исследован. Клиент выключает по
    /// нему туман войны (`_player_UpdateFOW`, player.script:456-457).
    pub fn balloon(&self) -> bool {
        self.balloon
    }

    /// Применить раскладку сторон. Не публично: команда и маска обязаны
    /// приходить парой из [`setup_teams`], иначе `team` и `enemy_mask`
    /// разъедутся и вопрос «враг ли» получит два разных ответа.
    pub(crate) fn set_diplomacy(&mut self, d: Diplomacy) {
        self.team = d.team;
        self.enemy_mask = d.enemy_mask;
    }

    /// `resefficiency[res]` — множитель добычи в процентах.
    pub fn efficiency(&self, kind: u8) -> i32 {
        self.res_efficiency
            .get(kind as usize)
            .copied()
            .unwrap_or(EFFICIENCY_BASE)
    }

    /// Расход запаса поля за удар: `Max(1, floor(100/(1+fieldlife/100)))`
    /// (onaclanimationreachedwork.inc:24). Целочисленно это
    /// `max(1, 10000 div (100 + fieldlife))` — деление точное, без float.
    pub fn field_res_dec(&self) -> i64 {
        let den = 100 + i64::from(self.field_life);
        if den <= 0 {
            // fieldlife <= -100 в данных не встречается; ветка ради тотальности.
            return 1;
        }
        (10_000 / den).max(1)
    }
}

/// Номер слота: владелец вне 0..[`MAX_PLAYERS`] прижимается к последнему —
/// то же правило, что у [`crate::World::player`].
fn slot(owner: u8) -> usize {
    (owner as usize).min(MAX_PLAYERS - 1)
}

/// Результат расстановки сторон для одного слота.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diplomacy {
    /// `gPlayer[i].team` после перенумерации, 1..12.
    pub team: u8,
    /// `gPlayer[i].enemyplmask`.
    pub enemy_mask: u16,
}

/// Расстановка сторон по командам лобби — ровно то, что оригинал делает при
/// старте карты. Функция чистая: вход — `gMap.players[i].team` двенадцати
/// слотов (недостающие считаются нулём), выход — команда и маска врагов
/// каждого слота. Порядок шагов повторяет оригинал.
///
/// **Шаг 1 — бит наёмника** (`initmapgen.inc:143-144`, дословно то же в
/// `initmap.inc:48-49`):
/// ```text
/// if i<>gc_MaxPlayerCount-1 then
/// gPlayer[i].enemyplmask := 1 shl (gc_MaxPlayerCount-1);
/// ```
/// Это ПРИСВАИВАНИЕ, а не `or`: стартовое значение `_player_Init`
/// (`255 xor (1 shl id)`, player.script:115) затирается у всех слотов, кроме
/// одиннадцатого. У одиннадцатого оно доживает — и это единственный путь, на
/// котором восьмибитная константа вообще что-то значит (см.
/// docs/design/f3-teams.md, «Мёртвая константа 255»).
///
/// **Шаг 2 — попарная расстановка** (`initmapgen.inc:154-165`):
/// ```text
/// if (myteam<>histeam) or (histeam=0) or (myteam=0) then
///    gPlayer[i].enemyplmask := gPlayer[i].enemyplmask or (1 shl j);
/// else AddPlayerFriendPlayer...
/// ```
/// Команда 0 = «сам за себя»: два игрока с нулевой командой всё равно враги.
///
/// **Шаг 3 — перенумерация** (`_player_SetupTeams(true)`, dogenerate.inc:2052,
/// player.script:2155-2172): команды становятся 1..N, безкомандный получает
/// свою. Обход по возрастанию слота, номер выдаётся по первому появлению.
///
/// Смены союзов в партии нет: `_player_MakeAlly`/`MakeEnemy` зовутся только
/// из сценарных триггеров (scenario.script:2175-2249), в скирмише кнопки нет
/// (`docs/spec/match-frame.md` §4.2). Поэтому у функции нет обратной операции.
pub fn setup_teams(lobby_teams: &[u8]) -> [Diplomacy; MAX_PLAYERS] {
    let lobby = |i: usize| lobby_teams.get(i).copied().unwrap_or(0);

    // Шаг 1. initmapgen.inc:143-144 — присваивание, не «or».
    let mut mask: [u16; MAX_PLAYERS] = std::array::from_fn(|i| {
        if i as u8 == MERCENARY {
            // player.script:115 — единственное место, где эта константа
            // доживает до игрока.
            255 ^ (1u16 << MERCENARY)
        } else {
            1u16 << MERCENARY
        }
    });

    // Шаг 2. initmapgen.inc:154-165.
    for (i, m) in mask.iter_mut().enumerate() {
        let my = lobby(i);
        for j in 0..MAX_PLAYERS {
            if i == j {
                continue;
            }
            let his = lobby(j);
            if my != his || his == 0 || my == 0 {
                *m |= 1u16 << j;
            }
        }
    }

    // Шаг 3. player.script:2155-2172.
    let mut team = [0u8; MAX_PLAYERS];
    let mut cur = 1u8;
    for i in 0..MAX_PLAYERS {
        if team[i] != 0 {
            continue;
        }
        team[i] = cur;
        let my = lobby(i);
        if my > 0 {
            for (j, t) in team.iter_mut().enumerate().skip(i + 1) {
                if lobby(j) == my {
                    *t = cur;
                }
            }
        }
        cur += 1;
    }

    std::array::from_fn(|i| Diplomacy {
        team: team[i],
        enemy_mask: mask[i],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Шаг 1 в чистом виде: у всех, кроме одиннадцатого, стоит бит наёмника
    /// (initmapgen.inc:143-144). Проверяется на раскладке, где команды всех
    /// слотов совпадают и НЕнулевые, — тогда шаг 2 не добавляет ни бита, и
    /// маска состоит ровно из того, что положил шаг 1.
    #[test]
    fn mercenary_bit_is_set_for_everyone_but_slot_eleven() {
        let all_one = [1u8; MAX_PLAYERS];
        let d = setup_teams(&all_one);
        for (i, di) in d.iter().enumerate() {
            if i as u8 == MERCENARY {
                // player.script:115: 255 xor (1 shl 11) = 0x8FF.
                assert_eq!(
                    di.enemy_mask, 0x8FF,
                    "у слота 11 доживает стартовое значение _player_Init"
                );
            } else {
                assert_eq!(
                    di.enemy_mask,
                    1u16 << MERCENARY,
                    "слот {i}: одна союзная команда, остаётся только бит наёмника"
                );
                assert!(di.enemy_mask & (1 << i) == 0, "слот {i} не враг сам себе");
            }
        }
    }

    /// Шаг 2, ветка «команда 0 = сам за себя» (initmapgen.inc:160): все нули —
    /// все попарно враги, и это ровно прежнее поведение ядра (`owner != owner`).
    #[test]
    fn team_zero_makes_everyone_mutual_enemies() {
        let d = setup_teams(&[]);
        for (a, da) in d.iter().enumerate() {
            for b in 0..MAX_PLAYERS {
                if a == b {
                    continue;
                }
                assert!(
                    da.enemy_mask & (1 << b) != 0,
                    "слот {a} обязан считать врагом слот {b}"
                );
            }
        }
    }

    /// Шаг 3: безкомандный получает СВОЮ команду, командные — общую
    /// (player.script:2155-2172). Номера выдаются по первому появлению.
    #[test]
    fn renumbering_gives_each_teamless_player_his_own_team() {
        // Слоты 0 и 2 в команде 5, слот 1 — сам за себя, дальше нули.
        let d = setup_teams(&[5, 0, 5]);
        assert_eq!(d[0].team, 1, "первый слот открывает команду 1");
        assert_eq!(d[2].team, 1, "его напарник получает тот же номер");
        assert_eq!(d[1].team, 2, "безкомандный — свою");
        // Слоты 3..11 безкомандны, поэтому получают свой номер = свой индекс:
        // 1 и 2 уже розданы слотам 0/2 и 1, дальше счётчик идёт вровень.
        for (n, di) in d.iter().enumerate().skip(3) {
            assert_eq!(di.team, n as u8, "слот {n}");
        }
        assert!(d.iter().all(|x| x.team >= 1), "нулевых команд не остаётся");
    }

    /// Матч 2×2: союзник не в маске, противник — в маске, и это симметрично.
    #[test]
    fn two_versus_two_masks() {
        let d = setup_teams(&[1, 1, 2, 2]);
        let enemy = |a: usize, b: usize| d[a].enemy_mask & (1u16 << b) != 0;
        assert!(!enemy(0, 1), "0 и 1 союзники");
        assert!(!enemy(1, 0));
        assert!(!enemy(2, 3), "2 и 3 союзники");
        assert!(enemy(0, 2), "0 и 2 из разных команд");
        assert!(enemy(2, 0));
        assert!(enemy(1, 3));
        // Пустые слоты 4..10 (команда 0) враждебны всем и всем враги.
        assert!(enemy(0, 4));
        assert!(enemy(4, 0));
        assert_eq!(d[0].team, d[1].team);
        assert_ne!(d[0].team, d[2].team);
    }
}
