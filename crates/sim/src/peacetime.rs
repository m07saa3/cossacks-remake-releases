//! Мирное время (`peacetime`): первые N минут партии агрессия по чужим
//! объектам запрещена.
//!
//! Спека — `docs/spec/match-options.md` §2 (планка **data**), разбор решений
//! порта — `docs/design/m5-economy-frame.md` §4. Пути ссылок — от
//! `D:\SteamLibrary\steamapps\common\Cossacks 3\data\`.
//!
//! # Здесь только срок, правила — в трёх других местах
//!
//! Этот модуль отвечает за ОДНО: код опции лобби → длительность перемирия.
//! Само правило территориальное и живёт там, где стоит у оригинала:
//!
//! * карта владения ячейками — [`crate::territory`] (`FillOwnerMap`,
//!   dogenerate.inc:1370-1428);
//! * гейт поиска цели — [`crate::combat::acquire`] и
//!   [`crate::building_combat`] (`_misc_IsCorrectScanCellOwner`,
//!   misc.script:2422-2425);
//! * правило урона «через границу гибнет стрелок» — `combat::peace_damage`
//!   (`_misc_DoDamage`, miscext2.script:294-326);
//! * запрет захвата на своей земле — [`crate::capture`]
//!   (`_misc_CheckCapture`, miscext.script:969-971).
//!
//! Отдельный запрет БЕЗ географии ровно один: приказ «атаковать объект» не
//! ищет жертвы нигде (`_misc_FixArgLists`, miscext.script:843) — приказ при
//! этом хранится и оживает сам, когда перемирие кончится.

/// Опция `peacetime` → минуты (`_misc_GetPeaceTime`, misc.script:4264-4282).
///
/// Коды `gc_mapsettings_peacetime_*` (dmscript.global:1055-1066): 0..9 дают
/// 0/10/20/30/45/60/90/120/180/240 минут, код 11 — 15 минут (спека §5.1,
/// разведка §6). Прочие коды (в том числе 10) — как «нет мирного времени».
pub fn minutes(option: u8) -> u64 {
    match option {
        0 => 0,
        1 => 10,
        2 => 20,
        3 => 30,
        4 => 45,
        5 => 60,
        6 => 90,
        7 => 120,
        8 => 180,
        9 => 240,
        11 => 15,
        _ => 0,
    }
}

/// Опция `peacetime` → тики: минуты × 60 с × [`crate::TICK_RATE`] тиков/с.
pub fn option_to_ticks(option: u8) -> u64 {
    minutes(option) * 60 * crate::TICK_RATE as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_11_is_fifteen_minutes() {
        // 15 минут (misc.script:4277, 4281) = 900 с = 18000 тиков (спека §13.8).
        assert_eq!(minutes(11), 15);
        assert_eq!(option_to_ticks(11), 900 * crate::TICK_RATE as u64);
        assert_eq!(option_to_ticks(11), 18_000);
    }

    #[test]
    fn code_zero_and_unknown_disable_peacetime() {
        assert_eq!(option_to_ticks(0), 0);
        assert_eq!(option_to_ticks(10), 0);
        assert_eq!(option_to_ticks(200), 0);
    }

    #[test]
    fn ladder_matches_original() {
        // 0/10/20/30/45/60/90/120/180/240 минут для кодов 0..9 (спека §5.1).
        let expect = [0, 10, 20, 30, 45, 60, 90, 120, 180, 240];
        for (code, m) in expect.iter().enumerate() {
            assert_eq!(minutes(code as u8), *m, "код {code}");
        }
    }
}
