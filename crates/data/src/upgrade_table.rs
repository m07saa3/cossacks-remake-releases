//! Дерево апгрейдов всех наций: чтение сгенерированной таблицы
//! `upgrades.txt`.
//!
//! Таблица снята с `data/scripts/lib/country.script` Steam-копии
//! (`cargo run -p spec-extractor -- --upgrades`) и КОММИТИТСЯ: `extracted/` в
//! git не идёт, а ядру дерево нужно без Steam-копии — та же схема, что у
//! строёв ([`super::formation_table`]).
//!
//! Разбор ленивый и без кэша: [`load`] проходит файл один раз и берёт строки
//! своей нации. Статиков нет намеренно — ядро не держит глобального состояния,
//! а нация строится десяток раз за партию.
//!
//! Формат описан в `tools/spec-extractor/src/upgrades.rs`.

use crate::nation::{
    Upgrade, UpgradeLink, NUM_PRICE_SLOTS, NUM_UPGRADE_TARGETS, NUM_UPGRADE_WEAPON_KINDS,
};

/// Сгенерированная таблица (см. модульный комментарий).
const TABLE: &str = include_str!("upgrades.txt");

/// Дерево одной нации.
#[derive(Debug, Default)]
pub(crate) struct NationUpgrades {
    /// `gCountry[cid].upgrade[1..]` — без сторожевого слота `null`.
    pub upgrades: Vec<Upgrade>,
    /// Требования по sid апгрейда, параллельно `upgrades`.
    pub reqs: Vec<Vec<String>>,
    /// `upgradelinks`; пустой `to` — обрыв цепочки (country.script:3748).
    pub links: Vec<UpgradeLink>,
    /// `upgradeprivate`.
    pub private: Vec<String>,
}

fn int(s: &str) -> i64 {
    s.parse().unwrap_or(0)
}

fn list(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    s.split(',').map(str::to_string).collect()
}

/// Дерево апгрейдов нации `cid`.
pub(crate) fn load(cid: u8) -> NationUpgrades {
    let mut out = NationUpgrades::default();
    let prefix_u = format!("U|{cid}|");
    let prefix_l = format!("L|{cid}|");
    let prefix_p = format!("P|{cid}|");
    for line in TABLE.lines() {
        if let Some(rest) = line.strip_prefix(&prefix_u) {
            let f: Vec<&str> = rest.split('|').collect();
            // sid|level|tooltip|itype|value|enabled|frames|x|y|цена|indiv|оружие|цели|требования
            if f.len() < 14 {
                continue;
            }
            let mut price = [0i64; NUM_PRICE_SLOTS];
            for (slot, v) in price[1..].iter_mut().zip(f[9].split(',')) {
                *slot = int(v);
            }
            let mut kinds = [0i32; NUM_UPGRADE_WEAPON_KINDS];
            for (slot, v) in kinds.iter_mut().zip(f[11].split(',')) {
                *slot = int(v) as i32;
            }
            let mut targets = list(f[12]);
            targets.truncate(NUM_UPGRADE_TARGETS);
            out.upgrades.push(Upgrade {
                id: f[0].to_string(),
                level: int(f[1]) as i32,
                tooltip_type: int(f[2]).clamp(0, 255) as u8,
                itype: int(f[3]).clamp(0, 255) as u8,
                value: int(f[4]),
                enabled: f[5] == "1",
                time_frames: int(f[6]),
                x: int(f[7]).clamp(0, 255) as u8,
                y: int(f[8]).clamp(0, 255) as u8,
                price,
                iarrparam1: kinds,
                sarrparam2: targets,
                individual: f[10] == "1",
            });
            out.reqs.push(list(f.get(13).copied().unwrap_or("")));
        } else if let Some(rest) = line.strip_prefix(&prefix_l) {
            let (from, to) = rest.split_once('|').unwrap_or((rest, ""));
            out.links.push(UpgradeLink {
                from: from.to_string(),
                to: to.to_string(),
            });
        } else if let Some(rest) = line.strip_prefix(&prefix_p) {
            out.private.push(rest.to_string());
        }
    }
    out
}
