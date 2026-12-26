//! Дерево апгрейдов ВСЕХ наций в компактную таблицу для `crates/data`.
//!
//! Источник — `data/scripts/lib/country.script` Steam-копии; раскрывается
//! мини-интерпретатором [`importer::gsclang`] по одному прогону на нацию
//! (`importer::editor::load_upgrades_for`). Смысл полей — `docs/spec/upgrades.md`
//! §3, конструкторы — `country.script:597-753`.
//!
//! Почему текст, а не сгенерированный Rust (как у строёв
//! `crates/data/src/formation_table.rs`): записей около шести тысяч, и в виде
//! литералов это несколько мегабайт исходника — минуты сборки на пустом месте.
//! Текстовая таблица кладётся рядом с кодом, коммитится (`extracted/` в git не
//! идёт, а ядру дерево нужно без Steam-копии) и разбирается на лету.
//!
//! Формат — по строке на запись, разделитель `|`:
//!
//! ```text
//! U|cid|sid|level|tooltip|itype|value|enabled|frames|x|y|цена|individual|виды оружия|цели|требования
//! L|cid|from|to        // upgradelinks; пустой `to` — обрыв цепочки
//! P|cid|sid            // upgradeprivate
//! ```
//!
//! Цена — шесть чисел через запятую (еда/дерево/камень/золото/железо/уголь),
//! виды оружия — три (`gc_obj_weapon_kind_*`), цели и требования — списки sid
//! через запятую.
//!
//! **У целей значимы пустые слоты в середине.** `sarrparam2` — не список, а
//! массив на 20 позиций: слоты 0..12 держат sid целей, а 13..18 — ПРОЦЕНТЫ
//! удешевления по ресурсам у `gc_upg_type_priceperc`
//! (`sarrparam2[12+res]`, country.script:3513, 3670-3671, 3759-3777;
//! читает player.script:1833-1843). Поэтому при записи режется только
//! ХВОСТ из пустых слотов, а дыра между целями и процентами сохраняется.

use anyhow::{Context, Result};
use importer::editor::{load_upgrades_for, NationUpgrades, COUNTRY_SIDS};
use std::path::Path;

/// Разбирает country.script для всех 24 наций.
pub fn read_all(game: &Path) -> Result<Vec<NationUpgrades>> {
    let mut out = Vec::new();
    for csid in COUNTRY_SIDS {
        out.push(
            load_upgrades_for(game, csid)
                .with_context(|| format!("дерево апгрейдов нации {csid}"))?,
        );
    }
    Ok(out)
}

/// Текст таблицы для `crates/data/src/upgrades.txt`.
pub fn emit(all: &[NationUpgrades]) -> String {
    let mut s = String::with_capacity(1 << 20);
    s.push_str("# СГЕНЕРИРОВАННЫЙ ФАЙЛ — не править руками.\n");
    s.push_str("# Источник: data/scripts/lib/country.script Steam-копии Cossacks 3.\n");
    s.push_str("# Генератор: cargo run -p spec-extractor -- --upgrades\n");
    s.push_str("# Формат и смысл полей — tools/spec-extractor/src/upgrades.rs.\n");
    s.push_str(
        "# U|cid|sid|level|tooltip|itype|value|enabled|frames|x|y|цена|indiv|оружие|цели|требования\n",
    );
    for n in all {
        // Слот 0 — пустышка `null` (country.script:3431), в таблицу не идёт:
        // сторожевой индекс оригинала нам не нужен.
        for u in n.upgrades.iter().skip(1) {
            let price = u
                .price
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let kinds = u
                .weapon_kinds
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(",");
            // Режется ТОЛЬКО хвост из пустых слотов; пустые в середине
            // значимы — между списком целей (0..12) и процентами `priceperc`
            // (13..18) почти всегда дыра.
            let mut targets = u.targets.clone();
            while targets.last().is_some_and(|t| t.is_empty()) {
                targets.pop();
            }
            debug_assert!(
                targets.iter().all(|t| !t.contains(',') && !t.contains('|')),
                "{}: слот целей ломает разделители таблицы",
                u.sid
            );
            s.push_str(&format!(
                "U|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{price}|{}|{kinds}|{}|{}\n",
                n.cid,
                u.sid,
                u.level,
                u.tooltiptype,
                u.itype,
                u.value,
                u8::from(u.enabled),
                u.time_frames,
                u.x,
                u.y,
                u8::from(u.individual),
                targets.join(","),
                u.reqs.join(","),
            ));
        }
        for l in &n.links {
            if l[0].is_empty() {
                continue;
            }
            s.push_str(&format!("L|{}|{}|{}\n", n.cid, l[0], l[1]));
        }
        for p in &n.private {
            s.push_str(&format!("P|{}|{}\n", n.cid, p));
        }
    }
    s
}
