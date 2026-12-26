//! Настройки партии и доступ к игроку: слоты и команды, стадия матча,
//! ресурсы, опции лобби (население, сложность, перемирие, рынок), апгрейды.

use super::*;

impl World {
    /// Учётные списки апгрейдов игрока (`done`, `enabled`, `inprogress`) —
    /// для тестов и инструментов, которым нужно отделить УЧЁТ выполнения от
    /// самого эффекта (`crates/sim/tests/upgrades.rs`, доказательство «эффект
    /// не мёртв»).
    pub fn clear_upgrade_state(&mut self, owner: u8) {
        let p = self.player_mut(owner);
        p.done.clear();
        p.upgrade_done_ticks.clear();
        p.enabled.clear();
        p.in_progress.clear();
        p.upgrade_start_ticks.clear();
    }

    /// Нация игрока (cid). Ставится в лобби/сценарии до первого тика: от неё
    /// зависит, какое дерево апгрейдов игроку доступно.
    pub fn set_nation(&mut self, owner: u8, cid: u8) {
        if (owner as usize) < MAX_PLAYERS {
            self.player_mut(owner).nation = cid;
        }
    }

    // ---- Состояние игрока ---------------------------------------------

    /// Состояние игрока; owner вне диапазона — состояние по умолчанию
    /// последнего слота (обращений к нему в тике не бывает: спавн такого
    /// owner игнорируется).
    pub fn player(&self, owner: u8) -> &PlayerState {
        let i = (owner as usize).min(MAX_PLAYERS - 1);
        &self.players[i]
    }

    pub(crate) fn player_mut(&mut self, owner: u8) -> &mut PlayerState {
        let i = (owner as usize).min(MAX_PLAYERS - 1);
        &mut self.players[i]
    }

    // ---- Стороны и союзы ----------------------------------------------

    /// **Единственная точка правды «враг ли»**: `b` — враг `a`.
    ///
    /// Оригинал спрашивает то же самое маской:
    /// `(gPlayer[a].enemyplmask and gPlayer[b].myplmask) <> 0`
    /// (unit.script:4940 — `_unit_SearchEnemyInCell`, главный путь выбора
    /// цели; тот же предикат в unit.script:4812 у корабельного варианта,
    /// в control.script:225, gui.script:3460 и miscext2.script:480).
    /// Отношение по устройству маски НЕ симметрично: спрашивать надо маской
    /// того, кто выбирает цель. После [`crate::player::setup_teams`]
    /// симметрия выходит всюду, кроме одного угла (слот наёмника в общей
    /// команде) — разбор в `docs/design/f3-teams.md` §4.
    pub fn is_enemy(&self, a: u8, b: u8) -> bool {
        self.player(a).is_enemy(b)
    }

    /// Расставить стороны по командам лобби (`gMap.players[i].team`) — как
    /// оригинал делает при генерации карты. Настройка МАТЧА: зовётся
    /// сценарием/лобби до первого тика, в партии союзы не меняются
    /// (`docs/spec/match-frame.md` §4.2). Недостающие слоты — команда 0
    /// («сам за себя»), правило раскладки — [`crate::player::setup_teams`].
    pub fn set_teams(&mut self, lobby_teams: &[u8]) {
        for (p, d) in self
            .players
            .iter_mut()
            .zip(crate::player::setup_teams(lobby_teams))
        {
            p.set_diplomacy(d);
        }
    }

    // ---- Рамка матча ----------------------------------------------------

    /// Рамка партии: песочница, идущая партия или посчитанный итог.
    pub fn stage(&self) -> MatchStage {
        self.stage
    }

    /// Расстановка бесплатна (сессия-песочница редактора). См. [`World::sandbox`].
    pub fn is_sandbox(&self) -> bool {
        self.sandbox
    }

    /// Объявить сессию ПЕСОЧНИЦЕЙ: расстановка из палитры перестаёт списывать
    /// ресурсы. Зовётся один раз до первого тика ([`crate::start::deploy`]).
    pub fn set_sandbox(&mut self, on: bool) {
        self.sandbox = on;
    }

    /// Итог матча посчитан (`_misc_CheckEndGame` нашёл одну команду среди
    /// живых). Симуляция при этом продолжается — см. [`MatchStage::Over`].
    pub fn match_over(&self) -> bool {
        self.stage == MatchStage::Over
    }

    /// Объявить ПАРТИЮ: слоты `slots` — играющие стороны
    /// (`gMap.players[i].bexists := True`, initmapgen.inc:102, 134), партия
    /// перешла в `gc_map_gamestage_started` (initmapgen.inc:266-267).
    ///
    /// Настройка МАТЧА: зовётся лобби/сценарием до первого тика (в ядре — из
    /// [`crate::start::deploy`]). Без неё мир остаётся песочницей, где ни
    /// поражений, ни конца партии не бывает: ровно так ведёт себя редактор
    /// оригинала (`initmap.inc:26-68` не ставит `bexists` никому).
    ///
    /// Спектаторов в списке быть не должно: у оригинала им сразу после
    /// генерации ставится `bexists := False`, `bleave := True`,
    /// `victorystate := lose` (initmapgen.inc:256-264), то есть спектатор —
    /// это НЕ играющий слот.
    ///
    /// Первый срок проверки живости — `id*0.25 + gc_global_TimeCheckExists`
    /// (player.script:138), то есть 40 тиков плюс 5 за номер слота.
    pub fn start_match(&mut self, slots: &[u8]) {
        self.stage = MatchStage::Running;
        for owner in slots {
            let i = (*owner as usize).min(MAX_PLAYERS - 1);
            let p = &mut self.players[i];
            p.present = true;
            p.in_game = true;
            p.left = false;
            p.victory = crate::victory::Victory::None;
            p.victory_tick = None;
            p.next_check =
                crate::victory::TIME_CHECK_EXISTS + crate::victory::FIRST_CHECK_STAGGER * i as u64;
        }
    }

    /// Пометить итог посчитанным (единственный вход — [`crate::victory`]).
    pub(crate) fn set_match_over(&mut self) {
        self.stage = MatchStage::Over;
    }

    /// Итог партии для игрока (`gPlayer[i].victorystate`) — то, по чему
    /// клиент показывает баннер «Победа»/«Поражение».
    pub fn victory(&self, owner: u8) -> crate::victory::Victory {
        self.player(owner).victory()
    }

    // ---- Рынок ---------------------------------------------------------

    /// Курс партии (`gEconomy`, dmscript.global:2058) — один на всех игроков.
    /// Для HUD, предпросмотра сделки на клиенте и тестов.
    pub fn economy(&self) -> &crate::market::Economy {
        &self.economy
    }

    pub(crate) fn economy_mut(&mut self) -> &mut crate::market::Economy {
        &mut self.economy
    }

    /// Сколько дадут за `amount` единиц `sell` в ресурсе `buy` по ТЕКУЩЕМУ
    /// курсу (`_res_MarketCalculateBuyAmount`, res.script:311-316).
    ///
    /// Существует ради клиента: предпросмотр в панели рынка оригинал считает
    /// той же функцией, что и саму сделку (showunitcontrol.inc:1116), — своей
    /// копии формулы в клиенте быть не должно.
    pub fn market_quote(&self, sell: u8, buy: u8, amount: i64) -> i64 {
        self.economy.quote(sell, buy, amount)
    }

    /// Полный вердикт сделки — тот же, что применит [`Command::Trade`]
    /// (в том числе проверка живого рынка). Для превью и подсказок клиента.
    pub fn can_trade(
        &self,
        market: BuildingId,
        sell: u8,
        buy: u8,
        amount: i64,
    ) -> Result<crate::market::TradePlan, crate::market::TradeError> {
        crate::market::check(self, market, sell, buy, amount)
    }

    /// ТРАТИМАЯ казна игрока (для HUD и проверок) — `gPlayer[pl].res`;
    /// owner вне диапазона — нули. Именно её показывает панель и читают все
    /// проверки «хватает ли» (`misc.script:766-792`), поэтому добытое
    /// появляется здесь с задержкой — см. [`crate::treasury`].
    pub fn resources(&self, owner: u8) -> [i64; NUM_RESOURCES] {
        self.resources
            .get(owner as usize)
            .copied()
            .unwrap_or([0; NUM_RESOURCES])
    }

    /// НАКОПИТЕЛЬ казны — `gPlayer[pl].setres`; owner вне диапазона — нули.
    /// Ни панели, ни проверкам он не нужен (в оригинале его не читает никто,
    /// кроме `WriteRes` и сетевых писателей): наружу он выставлен ради тестов
    /// и отладки задержки.
    pub fn pending_resources(&self, owner: u8) -> [i64; NUM_RESOURCES] {
        self.setres
            .get(owner as usize)
            .copied()
            .unwrap_or([0; NUM_RESOURCES])
    }

    /// Стартовая инициализация ресурсов (сценарий/лобби, до первого тика);
    /// owner вне диапазона игнорируется.
    ///
    /// Ставит ОБЕ копии, как это делает раздача стартовых ресурсов оригинала:
    /// `_res_SetResToPlayerByIndex` пишет только `setres` (`res.script:64`), но
    /// вызывающий тут же копирует его в `res` руками
    /// (`common.inc/initmapgen.inc:169-171`) — задержки на старте нет.
    pub fn set_resources(&mut self, owner: u8, amount: [i64; NUM_RESOURCES]) {
        if let Some(slot) = self.resources.get_mut(owner as usize) {
            *slot = amount;
        }
        if let Some(slot) = self.setres.get_mut(owner as usize) {
            *slot = amount;
        }
    }

    // ---- Опция карты «лимит населения» --------------------------------

    /// `gMap.settings.additional.limit` — 0 (без лимита) либо 1..8
    /// (dmscript.global:1090-1097). Расшифровка — [`crate::population::cap`].
    pub fn population_limit(&self) -> u8 {
        self.population_limit
    }

    /// Выставить опцию (лобби/сценарий, до первого тика). Значение вне 0..8
    /// игнорируется: в оригинале это лишняя ветка `case`, которая просто не
    /// срабатывает (doprogressorders.inc:143-151), и хранить его смысла нет.
    pub fn set_population_limit(&mut self, option: u8) {
        if option <= crate::population::MAP_LIMIT_COUNT {
            self.population_limit = option;
        }
    }

    // ---- Опция карты «монгольфьеры» ------------------------------------

    /// `gMap.settings.additional.balloon` — 0 «как есть», 1 «без шаров»,
    /// 2 «всем шар» (dmscript.global:1047-1049). Расшифровка и применение —
    /// [`crate::upgrade::balloon`].
    pub fn balloon_option(&self) -> u8 {
        self.balloon_option
    }

    /// Выставить опцию (лобби/сценарий, до первого тика). Значение вне 0..2
    /// игнорируется — у оригинала это ветка `case`, которая не срабатывает
    /// (player.script:2645-2658).
    ///
    /// Сам эффект опции применяет [`crate::start::deploy`] (у оригинала —
    /// `_player_ApplyMapSettings` при генерации карты): запрет `no` работает
    /// в [`crate::upgrade::access`] и без старта партии, а выдача `with`
    /// требует уже расставленных наций.
    pub fn set_balloon_option(&mut self, option: u8) {
        if option <= crate::upgrade::balloon::WITH {
            self.balloon_option = option;
        }
    }

    // ---- Голод: сложность и опция ---------------------------------------

    /// `gPlayer[i].difficulty` (-1..4) — определяет пороги голода и бунта.
    pub fn difficulty(&self) -> i8 {
        self.difficulty
    }

    /// Выставить сложность (лобби/сценарий, до первого тика). Диапазон
    /// `gc_player_difficulty_none..impossible` = -1..4 (dmscript.global:781-786);
    /// значения вне него прижимаются.
    pub fn set_difficulty(&mut self, difficulty: i8) {
        self.difficulty = difficulty.clamp(-1, 4);
        // Сложность матча — это сложность ЛЮДЕЙ: раздаём её всем слотам, а
        // ботам её потом перебьёт их уровень из лобби
        // ([`crate::start::deploy`]). Так мир без расстановки (весь корпус
        // голденов) ведёт себя ровно как до появления слотовой сложности.
        for owner in 0..MAX_PLAYERS as u8 {
            self.player_mut(owner).difficulty = self.difficulty;
        }
    }

    /// Сложность ОДНОГО слота (`gPlayer[i].difficulty`): уровень бота либо
    /// сложность матча у человека. Зовётся лобби/расстановкой до первого тика
    /// (initmapgen.inc:131-133).
    pub fn set_player_difficulty(&mut self, owner: u8, difficulty: i8) {
        if (owner as usize) < MAX_PLAYERS {
            self.player_mut(owner).difficulty = difficulty.clamp(-1, 4);
        }
    }

    // ---- Опции генератора карты -----------------------------------------

    /// Разыгранные опции генератора ([`crate::start::MapOptions`]).
    pub fn map_options(&self) -> crate::start::MapOptions {
        self.map_options
    }

    /// Выставить опции генератора (лобби/сценарий, до первого тика).
    /// Значения ожидаются УЖЕ разыгранными — [`crate::start::MapOptions::resolve`].
    pub fn set_map_options(&mut self, options: crate::start::MapOptions) {
        self.map_options = options;
    }

    /// `gProfile.bFamine` — включён ли голод (опция матча).
    pub fn famine_option(&self) -> bool {
        self.famine_option
    }

    /// Выставить опцию голода (лобби/сценарий, до первого тика).
    pub fn set_famine_option(&mut self, on: bool) {
        self.famine_option = on;
    }

    // ---- Мирное время ---------------------------------------------------

    /// `gMap.settings.additional.peacetime` — КОД опции 0..11.
    pub fn peacetime_option(&self) -> u8 {
        self.peacetime_option
    }

    /// `gfloat_peacetime` в ТИКАХ — до этого тика запрещена агрессия
    /// (0 = мирного времени нет). Для HUD и тестов.
    pub fn peacetime_ticks(&self) -> u64 {
        crate::peacetime::option_to_ticks(self.peacetime_option)
    }

    /// Выставить мирное время КОДОМ опции 0..11 (лобби/сценарий, до первого
    /// тика). Значение вне диапазона держится как есть — [`crate::peacetime`]
    /// трактует неизвестный код как «нет мирного времени».
    pub fn set_peacetime_option(&mut self, option: u8) {
        self.peacetime_option = option;
    }

    /// Мирное время идёт прямо сейчас: партия объявлена и тик не перевалил за
    /// `peacetime` (`gbool_peacemode`, dogenerate.inc:2060, nothing.inc:658).
    /// В песочнице мирного времени нет — как и всей рамки матча.
    pub fn peace_mode(&self) -> bool {
        let ticks = self.peacetime_ticks();
        self.stage != MatchStage::Sandbox && ticks > 0 && self.tick < ticks
    }

    /// Территории мирного времени (`gScanGrid[..].owner`) — см.
    /// [`crate::territory`].
    pub fn territory(&self) -> &crate::territory::Territory {
        &self.territory
    }

    /// Засеять территории волной от стартовых точек (`FillOwnerMap(spCount)`,
    /// dogenerate.inc:2062). `points` — ВСЕ точки карты со слотом, занявшим
    /// точку, либо [`crate::territory::NOBODY`]. Зовётся один раз, при подъёме
    /// партии ([`crate::start::deploy`]).
    pub fn fill_territory(&mut self, points: &[(V2, i8)]) {
        self.territory =
            crate::territory::Territory::fill(self.map.width(), self.map.height(), points);
    }

    /// `_misc_IsCorrectScanCellOwner` целиком, вместе с гейтом флага
    /// (misc.script:2422-2424): вне мирного времени — всегда `true`.
    /// Годится ли ячейка точки `pos` для ПОИСКА врага игроком `owner`.
    ///
    /// **Мир без территорий** (сетка пуста: партия поднята не через
    /// [`crate::start::deploy`], стартовых точек не было) идёт ПО БУКВЕ
    /// оригинала: пустая сетка — это сетка из одних `owner = −1`
    /// (dogenerate.inc:1377), ничейная земля годится для поиска всем
    /// (`owner < 0`, misc.script:2424), и перемирие в таком мире не защищает
    /// никого. Прежний консервативный срез «агрессии нет совсем» снят
    /// кирпичом N-K24.
    pub fn peace_cell_ok(&self, owner: u8, pos: V2) -> bool {
        if !self.peace_mode() {
            return true;
        }
        self.territory.cell_ok(owner, pos)
    }

    /// `_unit_IsOnEnemyTerritory` (unit.script:11618-11627): стои́т ли объект
    /// игрока `owner` на ЧУЖОЙ (в том числе ничейной) земле. Вне мирного
    /// времени вопрос не задаётся — предикат зовут только под флагом.
    pub fn on_foreign_territory(&self, owner: u8, pos: V2) -> bool {
        self.territory.on_foreign(owner, pos)
    }

    // ---- Опции правил (capture / cannons / marketdip) -------------------

    /// Режим захвата карты (`dmscript.global:1072–1075`).
    pub fn capture_option(&self) -> u8 {
        self.capture_option
    }

    /// Значение вне диапазона игнорируется, как у других опций матча.
    pub fn set_capture_option(&mut self, option: u8) {
        if option <= 3 {
            self.capture_option = option;
        }
    }

    /// `gMap.settings.additional.cannons` (0/1/2).
    pub fn cannons_option(&self) -> u8 {
        self.cannons_option
    }

    /// Выставить опцию `cannons` (лобби/сценарий). Значение вне 0..2 игнорируется.
    pub fn set_cannons_option(&mut self, option: u8) {
        if option <= 2 {
            self.cannons_option = option;
        }
    }

    /// `gMap.settings.additional.marketdip` (0..4).
    pub fn marketdip_option(&self) -> u8 {
        self.marketdip_option
    }

    /// Выставить опцию `marketdip` (лобби/сценарий). Значение вне 0..4 игнорируется.
    pub fn set_marketdip_option(&mut self, option: u8) {
        if option <= 4 {
            self.marketdip_option = option;
        }
    }

    // ---- Статистика партии ---------------------------------------------

    /// `gPlayer[owner].stat` — счётчики партии (экран итогов, тесты).
    pub fn stat(&self, owner: u8) -> &crate::stats::Statistics {
        self.player(owner).stat()
    }

    /// `gPlayer[owner].counter.scores` — очки игрока.
    pub fn scores(&self, owner: u8) -> i64 {
        self.player(owner).scores()
    }

    pub(crate) fn stat_mut(&mut self, owner: u8) -> &mut crate::stats::Statistics {
        self.player_mut(owner).stat_mut()
    }

    // ---- Выполненные апгрейды -----------------------------------------

    /// Выполненные апгрейды игрока (sid, по возрастанию) —
    /// `gPlayer[pl].upgstate[cid][i].done` (player.script:427).
    pub fn upgrades(&self, owner: u8) -> &[String] {
        &self.player(owner).done
    }

    /// `gPlayer[pl].upgstate[cid][ind].done` (player.script:427).
    pub fn has_upgrade(&self, owner: u8, sid: &str) -> bool {
        crate::player::contains_sorted(self.upgrades(owner), sid)
    }

    /// Тик применения общего улучшения по индексу в [`World::upgrade_defs`].
    /// На старте возможен Some(0). У служебного [`World::set_upgrade_done`]
    /// без применения и у индивидуальных улучшений времени нет.
    pub fn upgrade_done_tick(&self, owner: u8, def: u16) -> Option<u64> {
        self.player(owner).upgrade_done_ticks.get(&def).copied()
    }

    /// Общий флаг выполнения и время последнего заказа (unit.script:10302-10303).
    /// Отмена или завершение сбрасывает его даже при другом активном заказе.
    pub fn upgrade_start_tick(&self, owner: u8, def: u16) -> Option<u64> {
        self.player(owner).upgrade_start_ticks.get(&def).copied()
    }

    /// Улучшения для статистики и тики завершения в порядке [`World::upgrade_defs`].
    /// Фильтр showendgamestatistics.inc:262-274, до сортировки по времени.
    pub fn upgrade_timeline(&self, owner: u8) -> impl Iterator<Item = (&crate::UpgradeDef, u64)> {
        use crate::upgrade::upg_type;
        self.player(owner)
            .upgrade_done_ticks
            .iter()
            .filter_map(|(&def, &tick)| {
                let d = self.upgrade_defs.get(def as usize)?;
                (tick > 0
                    && d.level <= 2
                    && !matches!(d.itype, upg_type::DAMAGE | upg_type::PROTECTION))
                .then_some((d, tick))
            })
    }

    /// Отметить апгрейд выполненным БЕЗ эффекта и без цены; `false` — он уже
    /// был выполнен или sid пуст. Это не `_player_ApplyUpgrade` (он —
    /// [`crate::upgrade::apply`]), а служебный вход для сценариев и тестов.
    pub fn set_upgrade_done(&mut self, owner: u8, sid: &str) -> bool {
        if sid.is_empty() {
            return false;
        }
        crate::player::insert_sorted(&mut self.player_mut(owner).done, sid)
    }

    /// Снять отметку «выполнен»; `false` — апгрейда в списке не было.
    /// В оригинале апгрейды не откатываются, но захват здания и загрузка
    /// сохранения пересобирают `upgstate` целиком (player.script:3151-3210),
    /// а тестам нужен способ убрать требование из-под очереди.
    pub fn clear_upgrade(&mut self, owner: u8, sid: &str) -> bool {
        if !crate::player::remove_sorted(&mut self.player_mut(owner).done, sid) {
            return false;
        }
        let defs = &self.upgrade_defs;
        self.players[(owner as usize).min(MAX_PLAYERS - 1)]
            .upgrade_done_ticks
            .retain(|&def, _| defs[def as usize].sid != sid);
        true
    }

    /// Пометить/снять слот как БОТА (`gMap.players[i].bai`). Настройка МАТЧА:
    /// зовётся лобби/сценарием до первого тика. Гейтит заход ИИ
    /// ([`crate::ai::run`]).
    pub fn set_bot(&mut self, owner: u8, bot: bool) {
        if (owner as usize) < MAX_PLAYERS {
            self.player_mut(owner).bot = bot;
        }
    }

    /// За слотом играет бот.
    pub fn is_bot(&self, owner: u8) -> bool {
        self.player(owner).is_bot()
    }
}
