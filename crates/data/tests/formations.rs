//! Сверка «таблица в git == файл игры».
//!
//! [`data::formation::CATALOG`] коммитится (без него голдены не
//! воспроизводятся на машине без Steam-копии), поэтому обязана быть проверяема
//! против продукта — сырого разбора `formations.cfg`, который пишет
//! `cargo run -p spec-extractor -- --formations`. Файла нет — тест
//! ПРОПУСКАЕТСЯ: наличие игры не условие зелёного гейта.
//!
//! Планка — **data**: допуск ноль, сверяются все 149 записей побайтно.

use data::formation::{FormationDb, CATALOG};
use std::path::Path;

fn extracted() -> Option<FormationDb> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extracted/formations.ron");
    if !path.is_file() {
        eprintln!(
            "ПРОПУСК: нет {} — нужен `spec-extractor --formations` со Steam-копией",
            path.display()
        );
        return None;
    }
    Some(FormationDb::load(&path).expect("разбор extracted/formations.ron"))
}

/// Каждая запись каталога совпадает с записью файла: sid, symmetry, четыре
/// бонуса и КАЖДАЯ строка маски.
#[test]
fn catalog_is_byte_identical_to_the_file() {
    let Some(db) = extracted() else { return };
    assert_eq!(
        db.formations.len(),
        CATALOG.len(),
        "число записей разошлось: файл {} против таблицы {}",
        db.formations.len(),
        CATALOG.len()
    );
    for (i, (rec, def)) in db.formations.iter().zip(CATALOG.iter()).enumerate() {
        assert_eq!(rec.sid, def.sid, "запись {i}: порядок или sid");
        assert_eq!(rec.symmetry, def.symmetry, "{}: symmetry", rec.sid);
        assert_eq!(rec.bonus, def.bonus, "{}: бонусы", rec.sid);
        assert_eq!(
            rec.mask.len(),
            def.mask.len(),
            "{}: число строк маски",
            rec.sid
        );
        for (row, (a, b)) in rec.mask.iter().zip(def.mask.iter()).enumerate() {
            assert_eq!(a, b, "{} строка {row}", rec.sid);
        }
        // Производные числа init.script считаются одинаково у обоих типов.
        assert_eq!(rec.count_units(), def.count_units(), "{}", rec.sid);
        assert_eq!(rec.count_officers(), def.count_officers(), "{}", rec.sid);
        assert_eq!(rec.width(), def.width(), "{}", rec.sid);
        assert_eq!(rec.height(), def.height(), "{}", rec.sid);
    }
}

/// Файл игры: 149 записей, 9751 место рядовых суммарно, 36 записей с
/// офицерскими клетками (18 рабочих пехотных + 18 их `*NB`-копий).
#[test]
fn shipped_file_totals() {
    let Some(db) = extracted() else { return };
    assert_eq!(db.formations.len(), 149);
    let units: u32 = db.formations.iter().map(|f| f.count_units()).sum();
    assert_eq!(units, 9751, "сумма вместимостей всех масок");
    let with_officers = db
        .formations
        .iter()
        .filter(|f| f.count_officers() > 0)
        .count();
    assert_eq!(with_officers, 36, "клетки 'O' есть только у пехоты");
    assert!(
        db.formations.iter().all(|f| f.count_officers() % 2 == 0),
        "офицерских клеток всегда пара: офицер и барабанщик"
    );
    // sid уникальны — иначе `_misc_GetFormationIndexBySID` брал бы первую.
    let mut sids: Vec<&str> = db.formations.iter().map(|f| f.sid.as_str()).collect();
    sids.sort_unstable();
    let total = sids.len();
    sids.dedup();
    assert_eq!(sids.len(), total, "sid'ы строёв повторяются");
}
