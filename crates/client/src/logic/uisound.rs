//! Полифония 2D-звуков интерфейса (`docs/spec/music.md` §4.3).
//!
//! В оригинале интерфейсный звук играется двумя РАЗНЫМИ механизмами, и они
//! отличаются не громкостью, а тем, когда звук НЕ звучит:
//!
//! 1. **По индексу библиотеки** (`_sound_PlaySound`, `sound.script:494-530`) —
//!    `btnclick`, `construct`, `cancel`, `selectpeasant`, `selectship`,
//!    `drummer`, `bagpiper`, `officer`, `alarm`. Экземпляр звука создаётся по
//!    паре (тэг варианта, эмиттер), эмиттер один — слушатель. Значит один и тот
//!    же вариант не может звучать в двух копиях: код берёт случайный стартовый
//!    вариант и линейно перебирает кольцо до первого свободного, а если заняты
//!    все — звука нет вовсе. Антидребезга по времени тут НЕТ.
//! 2. **По имени файла** (`_misc_PlaySound`, `misc.script:6658-6676`) — `bld*`
//!    и `upg*`. Вариантов нет, тэг инкрементируется на каждый вызов (каждый раз
//!    новый экземпляр), зато есть антидребезг: подавляется ТОТ ЖЕ звук чаще
//!    чем раз в 0.3 с. Важная тонкость: оригинал помнит ОДНО последнее имя и
//!    одно время (`gstring_gui_lastguisoundname`, `gfloat_gui_lastguisoundtime`),
//!    поэтому `bldcen`, `bldbar`, `bldcen` подряд звучат все три — чужое имя
//!    сбрасывает таймер.
//!
//! Здесь — только числа и время, без Bevy: проигрывание в `crate::sound`.

use std::collections::BTreeMap;

/// Антидребезг звука по имени, сек (`misc.script:6663`).
pub const NAMED_DEBOUNCE: f32 = 0.3;

/// Кто из вариантов занят и что играло последним.
#[derive(Default)]
pub struct VoicePool {
    /// (имя семейства, номер варианта) → время, когда экземпляр освободится.
    busy: BTreeMap<(String, usize), f32>,
    /// Последний ИМЕННОЙ звук: (имя, время). Ровно одна пара, как в оригинале.
    last_named: Option<(String, f32)>,
    /// Стартовый вариант перебора. У оригинала `random`, у нас круговой
    /// счётчик: детерминизма сима это не касается, а энтропию тянуть незачем.
    salt: usize,
}

impl VoicePool {
    /// Выбрать свободный вариант индексного звука и занять его до `now + dur`.
    ///
    /// `dur(i)` — длительность варианта `i` в секундах (`soundcat::ogg_duration`).
    /// `None` — все варианты заняты, звука не будет (`sound.script:503-516`).
    pub fn pick_indexed(
        &mut self,
        name: &str,
        count: usize,
        now: f32,
        dur: impl Fn(usize) -> f32,
    ) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let start = self.salt % count;
        self.salt = self.salt.wrapping_add(1);
        for step in 0..count {
            let i = (start + step) % count;
            let free = self
                .busy
                .get(&(name.to_string(), i))
                .is_none_or(|end| *end <= now);
            if free {
                self.busy
                    .insert((name.to_string(), i), now + dur(i).max(0.0));
                return Some(i);
            }
        }
        None
    }

    /// Пропустить ли звук по имени: тот же самый — не чаще 0.3 с, чужой —
    /// сразу и со сбросом таймера (`misc.script:6663`).
    pub fn allow_named(&mut self, name: &str, now: f32) -> bool {
        if let Some((last, t)) = &self.last_named {
            if last == name && (now - t).abs() <= NAMED_DEBOUNCE {
                return false;
            }
        }
        self.last_named = Some((name.to_string(), now));
        true
    }

    /// Выбросить освободившиеся экземпляры (чтобы карта не росла всю партию).
    pub fn sweep(&mut self, now: f32) {
        self.busy.retain(|_, end| *end > now);
    }

    /// Сколько экземпляров занято на момент `now` — для тестов и отладки.
    pub fn busy_count(&self, now: f32) -> usize {
        self.busy.values().filter(|end| **end > now).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §4.3 п. 1: варианты берутся по кольцу и не повторяются, пока играют;
    /// когда заняты все — звука нет.
    #[test]
    fn indexed_runs_out_of_variants() {
        let mut p = VoicePool::default();
        let dur = |_: usize| 1.0;
        let a = p.pick_indexed("officer", 2, 0.0, dur).expect("первый");
        let b = p.pick_indexed("officer", 2, 0.1, dur).expect("второй");
        assert_ne!(a, b, "второй звук берёт ДРУГОЙ вариант");
        assert_eq!(
            p.pick_indexed("officer", 2, 0.2, dur),
            None,
            "оба варианта заняты — тишина"
        );
        // Через секунду первый освободился.
        assert!(p.pick_indexed("officer", 2, 1.05, dur).is_some());
    }

    /// Однокнопочный `btnclick`: повторный клик, пока сэмпл играет (0.27 с),
    /// звука не даёт — это и есть «дребезг» интерфейса оригинала.
    #[test]
    fn single_variant_click_does_not_overlap() {
        let mut p = VoicePool::default();
        let dur = |_: usize| 0.27;
        assert_eq!(p.pick_indexed("btnclick", 1, 0.0, dur), Some(0));
        assert_eq!(p.pick_indexed("btnclick", 1, 0.1, dur), None, "ещё играет");
        assert_eq!(p.pick_indexed("btnclick", 1, 0.3, dur), Some(0), "отыграл");
    }

    /// Разные семейства друг друга не занимают.
    #[test]
    fn families_are_independent() {
        let mut p = VoicePool::default();
        let dur = |_: usize| 1.0;
        assert!(p.pick_indexed("btnclick", 1, 0.0, dur).is_some());
        assert!(p.pick_indexed("cancel", 1, 0.0, dur).is_some());
        assert_eq!(p.busy_count(0.0), 2);
        p.sweep(2.0);
        assert_eq!(p.busy_count(2.0), 0, "освободившиеся выброшены");
    }

    /// §9.6 (`music.md`): два `bldcen` через 0.2 с → один звук, через 0.4 с →
    /// два; `bldcen` и сразу `bldbar` → два независимо от интервала.
    #[test]
    fn named_debounce_is_single_slot() {
        let mut p = VoicePool::default();
        assert!(p.allow_named("bldcen", 0.0));
        assert!(!p.allow_named("bldcen", 0.2), "тот же звук через 0.2 с");
        let mut p = VoicePool::default();
        assert!(p.allow_named("bldcen", 0.0));
        assert!(p.allow_named("bldcen", 0.4), "через 0.4 с — можно");
        let mut p = VoicePool::default();
        assert!(p.allow_named("bldcen", 0.0));
        assert!(p.allow_named("bldbar", 0.05), "чужое имя проходит сразу");
        assert!(
            p.allow_named("bldcen", 0.1),
            "и сбрасывает таймер прежнего — оригинал помнит ОДНО имя"
        );
    }
}
