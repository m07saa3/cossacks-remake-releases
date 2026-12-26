//! Лента системных сообщений `gLogMessages` — чистая часть (спека
//! `docs/spec/log-messages.md`).
//!
//! Здесь живёт всё, что не зависит ни от Bevy, ни от локали: хранилище на
//! восемь слотов с антидублем и переполнением (`_misc_ShowLogMessage`,
//! misc.script:868-912), кривая жизни строки и порядок строк
//! (`_misc_GUIVisualizeLogMessages`, miscext2.script:1201-1329), пульс
//! предупреждения и сборка текста «Недостаточно ресурсов»
//! (`_misc_PrepareLogMessageNotEnoughResourcesText`, misc.script:760-798).
//!
//! Рисование, локаль и детекторы событий — в bevy-модуле `crate::logmsg`
//! бинарника: сюда они не заходят, чтобы всё это проверялось тестами без окна.
//!
//! Время у ленты РЕАЛЬНОЕ (`GetCurrentTime`): пауза строки не задерживает
//! (спека §5 п. 12). Аргумент `now` во всех методах — секунды процесса.

/// `gc_MaxLogMessageCount` (dmscript.global:125).
pub const MAX_MESSAGES: usize = 8;

/// `cMessageFadeInTime` (miscext2.script:1206).
pub const FADE_IN: f32 = 0.75;

/// `cMessageShowTime` (miscext2.script:1208).
pub const SHOW_TIME: f32 = 8.0;

/// Возраст, до которого омолаживается повтор (misc.script:889-890).
pub const REPEAT_AGE: f32 = 2.0;

/// Возраст, с которым рождается `unitinfo` (misc.script:907-908).
pub const UNITINFO_AGE: f32 = 5.0;

/// Частота пульса предупреждения: `Sin(GetCurrentTime*7)`
/// (miscext2.script:1274).
pub const PULSE_RATE: f32 = 7.0;

/// Ресурсов в цене — столько же, сколько в ядре (`sim::NUM_RESOURCES`).
pub const NUM_RESOURCES: usize = 6;

/// Разделители между именем ресурса и числом в строке нехватки. В оригинале
/// они РАЗНЫЕ и несогласованные: еда/золото/железо/уголь — `': '`,
/// дерево/камень — `' - '` (misc.script:767, 772, 778, 784, 790, 796).
pub const RES_SEPARATORS: [&str; NUM_RESOURCES] = [": ", " - ", " - ", ": ", ": ", ": "];

/// Элементы списка нехватки соединяются `'. '` (misc.script:770 и далее).
const RES_JOIN: &str = ". ";

/// `gc_logmessagesid_*` (dmscript.global:838-861) — только те, что оригинал
/// действительно выдаёт.
///
/// Не заведены: `terrainpreventsshot`(2), `captured`(11), `shipbuilt`(14),
/// `lowshoot`(18) — в оригинале не вызываются нигде (спека §3.6), и
/// `none`(0) — его слот неотличим от пустого, из-за чего строка зависает на
/// экране (баг оригинала, спека §5 п. 5). По §7 п. 7 обе его строки выдаются
/// как [`LogId::Custom`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogId {
    Famine,
    ObstaclePreventShot,
    NotEnoughRes,
    NotEnoughFarms,
    PopulationLimitReached,
    CantShootNoGold,
    CantShootNoCoalOrIron,
    NoGold,
    UpgradeDone,
    BuildingDestroyed,
    BuildingBuilt,
    Custom,
    LowFood,
    LowGold,
    UnitInfo,
    AlarmAttack,
    AlarmCapture,
    AlarmAttacked,
    AlarmCaptured,
}

impl LogId {
    /// Числовой id оригинала (dmscript.global:838-861) — для отладки и
    /// сравнения со скриптами.
    pub fn code(self) -> u8 {
        match self {
            LogId::Famine => 1,
            LogId::ObstaclePreventShot => 3,
            LogId::NotEnoughRes => 4,
            LogId::NotEnoughFarms => 5,
            LogId::PopulationLimitReached => 6,
            LogId::CantShootNoGold => 7,
            LogId::CantShootNoCoalOrIron => 8,
            LogId::NoGold => 9,
            LogId::UpgradeDone => 10,
            LogId::BuildingDestroyed => 12,
            LogId::BuildingBuilt => 13,
            LogId::Custom => 15,
            LogId::LowFood => 16,
            LogId::LowGold => 17,
            LogId::UnitInfo => 19,
            LogId::AlarmAttack => 20,
            LogId::AlarmCapture => 21,
            LogId::AlarmAttacked => 22,
            LogId::AlarmCaptured => 23,
        }
    }

    /// Ключ локали `таблица|ключ` (`TConst.logmessage[]`,
    /// classes.script:4599-4622). `custom` и `unitinfo` делят `log.none` с
    /// шаблоном `%s1%%s2%`.
    pub fn locale(self) -> (&'static str, &'static str) {
        match self {
            LogId::Famine => ("gui", "log.famine"),
            LogId::ObstaclePreventShot => ("gui", "log.obstaclepreventshot"),
            LogId::NotEnoughRes => ("gui", "log.notenoughres"),
            LogId::NotEnoughFarms => ("gui", "log.notenoughfarms"),
            LogId::PopulationLimitReached => ("gui", "log.populationlimitreached"),
            LogId::CantShootNoGold => ("gui", "log.cantshootnogold"),
            LogId::CantShootNoCoalOrIron => ("gui", "log.cantshootnocoaloriron"),
            LogId::NoGold => ("gui", "log.nogold"),
            LogId::UpgradeDone => ("gui", "log.upgradedone"),
            LogId::BuildingDestroyed => ("gui", "log.buildingdestroyed"),
            LogId::BuildingBuilt => ("gui", "log.buildingbuilt"),
            LogId::Custom | LogId::UnitInfo => ("gui", "log.none"),
            LogId::LowFood => ("gui", "log.lowfood"),
            LogId::LowGold => ("gui", "log.lowgold"),
            LogId::AlarmAttack => ("misc", "log.alarmattack"),
            LogId::AlarmCapture => ("misc", "log.alarmcapture"),
            LogId::AlarmAttacked => ("misc", "log.alarmattacked"),
            LogId::AlarmCaptured => ("misc", "log.alarmcaptured"),
        }
    }

    /// Запасной русский текст на случай, когда копии игры нет (локаль пуста):
    /// оригинал в этом случае показал бы сам ключ (misc.script:744-748), но
    /// `gui|log.famine` на экране — это заведомо хуже готовой строки.
    /// Тексты — дословно `data/locale/ru/gui.txt:43-78` и
    /// `data/locale/ru/misc.txt:243-250`.
    pub fn fallback_ru(self) -> &'static str {
        match self {
            LogId::Famine => "ТРЕВОГА! В ВАШЕМ ГОСУДАРСТВЕ ГОЛОД!",
            LogId::ObstaclePreventShot => "%s1%: %s2% не позволяет стрелять.",
            LogId::NotEnoughRes => "Недостаточно ресурсов: %s1%",
            LogId::NotEnoughFarms => "Не хватает жилых мест!",
            LogId::PopulationLimitReached => "Достигнут предел населения!",
            LogId::CantShootNoGold => "У Вас нет золота, %s1% не может стрелять.",
            LogId::CantShootNoCoalOrIron => "У Вас нет угля или железа, %s1% не может стрелять.",
            LogId::NoGold => "ТРЕВОГА!!! У ВАС ЗАКОНЧИЛОСЬ ЗОЛОТО!!! МЯТЕЖ НЕИЗБЕЖЕН!!!",
            LogId::UpgradeDone => "Улучшение выполнено: %s1%",
            LogId::BuildingDestroyed => "У Вас потери: %s1%",
            LogId::BuildingBuilt => "Построено здание: %s1%",
            LogId::Custom | LogId::UnitInfo => "%s1%%s2%",
            LogId::LowFood => {
                "У вас заканчивается еда! Производство некоторых войск приостановлено."
            }
            LogId::LowGold => "У вас заканчивается золото! Ваши наемники вот-вот восстанут.",
            LogId::AlarmAttack => "Ваш юнит атакует врага.",
            LogId::AlarmCapture => "Ваш юнит захватил вражеского юнита или здание.",
            LogId::AlarmAttacked => "Ваш юнит или здание атакованы.",
            LogId::AlarmCaptured => "Ваш юнит или здание были захвачены.",
        }
    }

    /// `bWarning` (miscext2.script:1252-1257): пульсирует белым↔красным ВСЁ,
    /// кроме четырёх «спокойных» строк.
    pub fn is_warning(self) -> bool {
        !matches!(
            self,
            LogId::UpgradeDone | LogId::BuildingBuilt | LogId::Custom | LogId::UnitInfo
        )
    }
}

/// Слот ленты — `TLogMessage` (classes.script:4383-4389). `id = None` — слот
/// пуст (в оригинале это `gc_logmessagesid_none`, §3.1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogSlot {
    pub id: Option<LogId>,
    pub s1: String,
    pub s2: String,
    /// Момент записи в секундах реального времени.
    pub time: f32,
    /// `ballowdublicates` — слот выведен из-под антидубля.
    pub allow_dup: bool,
}

/// Готовая к отрисовке строка кадра.
#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    pub id: LogId,
    pub s1: String,
    pub s2: String,
    /// `enum` оригинала (miscext2.script:1231): 1 у самой свежей строки,
    /// дальше вверх. Смещение строки от якоря — `−enum·fontheight`.
    pub row: usize,
    /// `SetGUIElementUserBlend` — общий множитель прозрачности строки и тени.
    pub alpha: f32,
    /// Пульсирует ли строка (см. [`LogId::is_warning`]).
    pub warning: bool,
}

/// `gLogMessages` — `TLogMessages` (classes.script:4391-4441).
#[derive(Clone, Debug, Default)]
pub struct LogMessages {
    msg: [LogSlot; MAX_MESSAGES],
    count: usize,
}

impl LogMessages {
    /// `count` — занятых слотов (слот 0 самый старый, `count-1` самый свежий).
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn slot(&self, i: usize) -> &LogSlot {
        &self.msg[i]
    }

    /// `ClearAll` (classes.script:4426-4441) — очистка при старте матча
    /// (doinitialize.inc:246-250).
    pub fn clear_all(&mut self) {
        for i in 0..MAX_MESSAGES {
            self.clear(i);
        }
        self.count = 0;
    }

    /// `Clear(i)` (classes.script:4395-4402).
    fn clear(&mut self, i: usize) {
        self.msg[i] = LogSlot::default();
    }

    /// `CalcCount` (classes.script:4403-4412).
    fn calc_count(&mut self) {
        self.count = self.msg.iter().filter(|m| m.id.is_some()).count();
    }

    /// `Sort` (classes.script:4413-4424) — ОДИН проход вперёд, не полная
    /// сортировка: дырка проезжает на позицию за вызов, а вызывается он раз в
    /// кадр из отрисовки.
    fn sort_once(&mut self) {
        for i in 0..MAX_MESSAGES - 1 {
            if self.msg[i].id.is_none() && self.msg[i + 1].id.is_some() {
                self.msg[i] = std::mem::take(&mut self.msg[i + 1]);
            }
        }
    }

    /// `_misc_ShowLogMessage` (misc.script:870-912) — дословно.
    ///
    /// Порядок важен: антидубль сканирует ВСЕ восемь слотов и может выйти,
    /// не добавив строки; проверка переполнения идёт ПОСЛЕ него, поэтому
    /// повтор омолаживается даже при полной ленте (§3.2 п. 4).
    pub fn show(
        &mut self,
        now: f32,
        id: LogId,
        s1: impl Into<String>,
        s2: impl Into<String>,
        allow_dup: bool,
    ) {
        let s1 = s1.into();
        let s2 = s2.into();
        if !allow_dup {
            let mut resort = false;
            for i in 0..MAX_MESSAGES {
                if id == LogId::UnitInfo {
                    // Строка «инфо о юните» на экране одна: прежние сносятся.
                    if self.msg[i].id == Some(LogId::UnitInfo) {
                        self.clear(i);
                        resort = true;
                    }
                    continue;
                }
                if !self.msg[i].allow_dup
                    && self.msg[i].id == Some(id)
                    && self.msg[i].s1 == s1
                    && self.msg[i].s2 == s2
                {
                    // Второй строки не будет: старой ставится возраст 2 с (и
                    // только если ей уже больше двух — иначе не трогаем вовсе).
                    if now - self.msg[i].time > REPEAT_AGE {
                        self.msg[i].time = now - REPEAT_AGE;
                    }
                    return;
                }
            }
            if resort {
                self.sort_once();
                self.calc_count();
            }
        }
        let ind = self.count;
        if ind >= MAX_MESSAGES {
            return; // переполнение теряет молча (misc.script:901-902)
        }
        self.msg[ind] = LogSlot {
            id: Some(id),
            s1,
            s2,
            time: if id == LogId::UnitInfo {
                now - UNITINFO_AGE
            } else {
                now
            },
            allow_dup,
        };
        self.count = ind + 1;
    }

    /// Кадр ленты: строки к отрисовке сверху вниз по возрасту (от самой свежей
    /// к самой старой), затем уборка невидимых слотов, `Sort` и `CalcCount` —
    /// ровно как в `_misc_GUIVisualizeLogMessages` (miscext2.script:1220-1327).
    ///
    /// Побочный эффект `:1258-1268` (омоложение ДРУГИХ слотов с той же тройкой)
    /// не переносится: такие дубли [`LogMessages::show`] не создаёт, ветка
    /// недостижима (спека §3.3 п. 10).
    pub fn frame(&mut self, now: f32) -> Vec<LogLine> {
        let mut out = Vec::new();
        if self.count == 0 {
            return out; // при пустой ленте процедура не делает ничего (§3.3 п. 1)
        }
        for i in (0..self.count).rev() {
            let Some(id) = self.msg[i].id else {
                continue;
            };
            let alpha = alpha_at(now - self.msg[i].time);
            if alpha <= 0.0 {
                continue; // невидимая строка на этом же кадре и убирается
            }
            out.push(LogLine {
                id,
                s1: self.msg[i].s1.clone(),
                s2: self.msg[i].s2.clone(),
                row: self.count - i,
                alpha,
                warning: id.is_warning(),
            });
        }
        for i in 0..MAX_MESSAGES {
            if self.msg[i].id.is_some() && alpha_at(now - self.msg[i].time) <= 0.0 {
                self.clear(i);
            }
        }
        self.sort_once();
        self.calc_count();
        out
    }
}

/// Непрозрачность строки по её возрасту (miscext2.script:1291-1309):
/// 0…0.75 с — линейное появление (но не ноль: пол 0.001), дальше
/// `Clamp(Lerp(-8, 1, 8/delta), 0, 1)` = `72/delta − 8`, то есть полная
/// видимость до ~8 с и гиперболическое затухание к нулю на ~9 с.
pub fn alpha_at(delta: f32) -> f32 {
    if delta < FADE_IN {
        let a = delta / FADE_IN;
        if a <= 0.0 {
            0.001
        } else {
            a
        }
    } else {
        let a = SHOW_TIME / (delta + 0.001);
        (-8.0 + 9.0 * a).clamp(0.0, 1.0)
    }
}

/// `koef = Lerp(0, 1, (Sin(GetCurrentTime*7)+1)/2)` (miscext2.script:1274).
/// Аргумент — АБСОЛЮТНОЕ время, поэтому все предупреждения пульсируют в одной
/// фазе (спека §6.1).
pub fn warning_koef(now: f32) -> f32 {
    ((now * PULSE_RATE).sin() + 1.0) / 2.0
}

/// Цвет предупреждения: белый↔красный через розовый — `R = 1`,
/// `G = B = 1 − koef` (miscext2.script:1275-1280).
pub fn warning_rgb(now: f32) -> [f32; 3] {
    let k = warning_koef(now);
    [1.0, 1.0 - k, 1.0 - k]
}

/// Подстановка `%s1%`/`%s2%` (miscext2.script:1233-1250). У `unitinfo` `%s2%`
/// затирается пустотой: `s2` там только ключ тождества.
pub fn format_text(template: &str, id: LogId, s1: &str, s2: &str) -> String {
    let mut text = template.replace("%s1%", s1);
    text = text.replace("%s2%", if id == LogId::UnitInfo { "" } else { s2 });
    text
}

/// `_misc_PrepareLogMessageNotEnoughResourcesText` (misc.script:762-798).
///
/// В список попадают ресурсы, которых СТРОГО меньше цены, и кладётся в него
/// ПОЛНАЯ цена, а не размер недостачи (спека §7 п. 8). Разделители — из
/// [`RES_SEPARATORS`], элементы соединяются `'. '`.
pub fn not_enough_res_text(
    have: &[i64; NUM_RESOURCES],
    cost: &[i64; NUM_RESOURCES],
    names: &[String; NUM_RESOURCES],
) -> String {
    let mut text = String::new();
    for k in 0..NUM_RESOURCES {
        if have[k] >= cost[k] {
            continue;
        }
        if !text.is_empty() {
            text.push_str(RES_JOIN);
        }
        text.push_str(&names[k]);
        text.push_str(RES_SEPARATORS[k]);
        text.push_str(&cost[k].to_string());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> [String; NUM_RESOURCES] {
        [
            "Еда".into(),
            "Дерево".into(),
            "Камень".into(),
            "Золото".into(),
            "Железо".into(),
            "Уголь".into(),
        ]
    }

    /// §9 п. 3: кривая жизни строки по контрольным точкам спеки.
    #[test]
    fn alpha_curve() {
        assert_eq!(alpha_at(0.0), 0.001);
        assert!((alpha_at(0.4) - 0.5333333).abs() < 1e-4);
        assert!((alpha_at(1.0) - 1.0).abs() < 1e-6);
        assert!((alpha_at(8.0) - 1.0).abs() < 2e-3, "{}", alpha_at(8.0));
        assert!((alpha_at(8.5) - 0.4696).abs() < 1e-3, "{}", alpha_at(8.5));
        assert_eq!(alpha_at(9.0), 0.0);
        assert_eq!(alpha_at(100.0), 0.0);
        // Появление линейно и монотонно.
        assert!(alpha_at(0.2) < alpha_at(0.5) && alpha_at(0.5) < alpha_at(0.74));
    }

    /// §9 п. 3: на девятой секунде слот очищен и `count` уменьшился.
    #[test]
    fn line_dies_and_frees_slot() {
        let mut log = LogMessages::default();
        log.show(0.0, LogId::BuildingBuilt, "Казарма", "", false);
        assert_eq!(log.count(), 1);
        assert_eq!(log.frame(0.5).len(), 1);
        assert_eq!(log.frame(8.9).len(), 1, "до девятой секунды ещё видна");
        assert!(log.frame(9.0).is_empty(), "на девятой пропала");
        assert_eq!(log.count(), 0, "слот освобождён");
        assert!(log.slot(0).id.is_none());
    }

    /// §9 п. 1: повтор тройки (id, s1, s2) не создаёт второй строки, а старой
    /// ставит возраст ровно 2 с — и только если ей было больше двух.
    #[test]
    fn repeat_collapses_and_rejuvenates() {
        let mut log = LogMessages::default();
        log.show(0.0, LogId::NotEnoughRes, "Дерево - 100", "", false);
        // Моложе двух секунд — не меняется ничего.
        log.show(1.0, LogId::NotEnoughRes, "Дерево - 100", "", false);
        assert_eq!(log.count(), 1);
        assert_eq!(log.slot(0).time, 0.0);
        // Старше двух — возраст становится ровно 2 с.
        log.show(5.0, LogId::NotEnoughRes, "Дерево - 100", "", false);
        assert_eq!(log.count(), 1);
        assert_eq!(log.slot(0).time, 3.0);
        // Появление заново НЕ проигрывается: возраст 2 с — это стадия показа.
        assert_eq!(alpha_at(5.0 - log.slot(0).time), 1.0);
        // §5 п. 3: другой s1 — другая строка.
        log.show(5.0, LogId::NotEnoughRes, "Камень - 200", "", false);
        assert_eq!(log.count(), 2);
    }

    /// §9 п. 7: `ballowdublicates = True` (апгрейды и потери) антидубль
    /// обходит — три одинаковых события дают три строки.
    #[test]
    fn allow_dup_makes_separate_lines() {
        let mut log = LogMessages::default();
        for _ in 0..3 {
            log.show(0.0, LogId::BuildingDestroyed, "Казарма", "", true);
        }
        assert_eq!(log.count(), 3);
        for _ in 0..3 {
            log.show(0.0, LogId::NotEnoughFarms, "", "", false);
        }
        assert_eq!(log.count(), 4, "а отказы схлопнулись в одну");
    }

    /// §9 п. 2: девятая строка теряется молча, первая остаётся на месте.
    #[test]
    fn overflow_drops_new_keeps_old() {
        let mut log = LogMessages::default();
        for i in 0..MAX_MESSAGES {
            log.show(0.0, LogId::NotEnoughRes, format!("res {i}"), "", false);
        }
        assert_eq!(log.count(), MAX_MESSAGES);
        log.show(1.0, LogId::NotEnoughRes, "девятая", "", false);
        assert_eq!(log.count(), MAX_MESSAGES);
        assert_eq!(log.slot(0).s1, "res 0", "первая на месте");
        assert!(log.slot(7).s1 != "девятая");
        // Повтор существующей строки при полной ленте всё равно омолаживается:
        // проверка переполнения стоит ПОСЛЕ антидубля (§3.2 п. 4).
        log.show(5.0, LogId::NotEnoughRes, "res 0", "", false);
        assert_eq!(log.slot(0).time, 3.0);
    }

    /// §9 п. 4: самая свежая строка — нижняя (`row = 1`), старые уходят вверх.
    #[test]
    fn rows_count_from_the_freshest() {
        let mut log = LogMessages::default();
        log.show(0.0, LogId::BuildingBuilt, "первое", "", false);
        log.show(0.0, LogId::BuildingBuilt, "второе", "", false);
        log.show(0.0, LogId::BuildingBuilt, "третье", "", false);
        let lines = log.frame(1.0);
        assert_eq!(
            lines
                .iter()
                .map(|l| (l.s1.as_str(), l.row))
                .collect::<Vec<_>>(),
            vec![("третье", 1), ("второе", 2), ("первое", 3)]
        );
    }

    /// Дырка от умершей строки заезжает вперёд, и порядок остаётся «свежая
    /// снизу» (`Sort` + `CalcCount`, miscext2.script:1326-1327).
    #[test]
    fn dead_slot_compacts() {
        let mut log = LogMessages::default();
        log.show(0.0, LogId::BuildingBuilt, "старое", "", false);
        log.show(5.0, LogId::BuildingBuilt, "новое", "", false);
        // 9.5 с: первая умерла, вторая ещё жива (ей 4.5 с).
        let lines = log.frame(9.5);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].s1, "новое");
        assert_eq!(log.count(), 1);
        assert_eq!(log.slot(0).s1, "новое", "дырка съехала, строка в слоте 0");
        assert_eq!(log.frame(9.6)[0].row, 1, "и стала самой свежей");
    }

    /// §3.2 п. 2 и §5 п. 8: строка `unitinfo` на экране одна, рождается
    /// пятисекундной и живёт четыре секунды.
    #[test]
    fn unitinfo_is_single_and_short_lived() {
        let mut log = LogMessages::default();
        log.show(
            10.0,
            LogId::UnitInfo,
            "Пикинёр (Австрия) (60/60)",
            "h1",
            false,
        );
        log.show(
            10.0,
            LogId::UnitInfo,
            "Мушкетёр (Австрия) (60/60)",
            "h2",
            false,
        );
        assert_eq!(log.count(), 1);
        assert_eq!(log.slot(0).s1, "Мушкетёр (Австрия) (60/60)");
        assert_eq!(log.slot(0).time, 5.0, "рождается с возрастом 5 с");
        assert_eq!(log.frame(13.9).len(), 1);
        assert!(log.frame(14.0).is_empty(), "живёт 4 с вместо 9");
        // %s2% у неё затирается (ключ тождества на экран не идёт).
        assert_eq!(
            format_text("%s1%%s2%", LogId::UnitInfo, "Пикинёр", "h1"),
            "Пикинёр"
        );
    }

    /// §9 п. 5: пульсируют все, кроме четырёх спокойных строк; пульс —
    /// белый↔красный при постоянном `R = 1`, фаза общая.
    #[test]
    fn warning_pulse() {
        assert!(!LogId::BuildingBuilt.is_warning());
        assert!(!LogId::UpgradeDone.is_warning());
        assert!(!LogId::Custom.is_warning());
        assert!(!LogId::UnitInfo.is_warning());
        assert!(LogId::NotEnoughRes.is_warning());
        assert!(LogId::Famine.is_warning());
        assert!(LogId::AlarmCaptured.is_warning());
        // koef пробегает 0..1 и возвращается: период 2π/7 ≈ 0.8976 с.
        let quarter = std::f32::consts::FRAC_PI_2 / PULSE_RATE;
        assert!(
            (warning_koef(quarter) - 1.0).abs() < 1e-5,
            "гребень — красный"
        );
        assert!(
            (warning_koef(3.0 * quarter)).abs() < 1e-5,
            "впадина — белый"
        );
        let rgb = warning_rgb(3.0 * quarter);
        assert!((rgb[0] - 1.0).abs() < 1e-5 && (rgb[1] - 1.0).abs() < 1e-5);
        let rgb = warning_rgb(quarter);
        assert!((rgb[0] - 1.0).abs() < 1e-5 && rgb[1].abs() < 1e-5 && rgb[2].abs() < 1e-5);
        // Фаза общая: две строки, записанные в разные моменты, красятся одним
        // цветом — аргумент пульса не возраст строки, а абсолютное время.
        assert_eq!(warning_rgb(3.7), warning_rgb(3.7));
    }

    /// §9 п. 6: разделители в строке нехватки разные, перечисление через '. ',
    /// в списке — полная цена.
    #[test]
    fn not_enough_res_line() {
        let n = names();
        let have = [0i64; NUM_RESOURCES];
        let mut cost = [0i64; NUM_RESOURCES];
        cost[1] = 100; // дерево
        cost[2] = 200; // камень
        assert_eq!(
            not_enough_res_text(&have, &cost, &n),
            "Дерево - 100. Камень - 200"
        );
        // Еда/золото/железо/уголь — через двоеточие.
        let cost = [50, 0, 0, 300, 10, 20];
        assert_eq!(
            not_enough_res_text(&have, &cost, &n),
            "Еда: 50. Золото: 300. Железо: 10. Уголь: 20"
        );
        // Хватает — ресурс в список не идёт; сравнение строгое.
        let have = [50, 0, 0, 0, 0, 0];
        let cost = [50, 0, 0, 0, 0, 0];
        assert_eq!(not_enough_res_text(&have, &cost, &n), "");
        let cost = [51, 0, 0, 0, 0, 0];
        assert_eq!(not_enough_res_text(&have, &cost, &n), "Еда: 51");
    }

    /// Шаблон и подстановка: ключи локали совпадают с `TConst.logmessage[]`.
    #[test]
    fn templates_and_keys() {
        assert_eq!(LogId::Famine.locale(), ("gui", "log.famine"));
        assert_eq!(LogId::AlarmAttacked.locale(), ("misc", "log.alarmattacked"));
        assert_eq!(LogId::Custom.locale(), ("gui", "log.none"));
        assert_eq!(LogId::UnitInfo.locale(), ("gui", "log.none"));
        assert_eq!(LogId::BuildingBuilt.code(), 13);
        assert_eq!(
            format_text(
                LogId::NotEnoughRes.fallback_ru(),
                LogId::NotEnoughRes,
                "Дерево - 100",
                ""
            ),
            "Недостаточно ресурсов: Дерево - 100"
        );
        assert_eq!(
            format_text("%s1%%s2%", LogId::Custom, "Игрок вышел", ": Вася"),
            "Игрок вышел: Вася"
        );
    }

    /// Очистка ленты при старте матча (doinitialize.inc:246-250).
    #[test]
    fn clear_all_empties_ribbon() {
        let mut log = LogMessages::default();
        log.show(0.0, LogId::Famine, "", "", false);
        log.show(0.0, LogId::BuildingBuilt, "Казарма", "", false);
        log.clear_all();
        assert_eq!(log.count(), 0);
        assert!(log.frame(0.1).is_empty());
    }
}
