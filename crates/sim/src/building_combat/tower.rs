//! Бойницы башен и португальского порта. Порядок файла сохраняет
//! номер точки при выборе через RandomExt (weapon.script:1086–1133).

use super::shotpoints::{choose, contains};
use crate::{BuildingId, Fx, World, V2};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// Один SHOTTOWER за залп. Координаты и высота абсолютные, направление
/// вспышки задаёт dest − start (weapon.script:1130–1133).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TowerShot {
    pub building: BuildingId,
    pub weapon: u16,
    pub port: u8,
    pub start: V2,
    pub height: Fx,
    pub dest: V2,
}

#[derive(Clone, Copy)]
struct Port {
    sector: [Fx; 2],
    offset: V2,
    height: Fx,
}

const fn port(min: &str, max: &str, x: &str, y: &str, z: &str) -> Port {
    Port {
        sector: [Fx::lit(min), Fx::lit(max)],
        offset: V2 {
            x: Fx::lit(x),
            y: Fx::lit(z),
        },
        height: Fx::lit(y),
    }
}

// game/var/objcustom.cfg:11041–11098, ShotPoints.
#[rustfmt::skip]
const EURTOW: [Port; 7] = [
    port("15", "75", "0.56632000207901", "2.1", "0.565320789813995"), // 11042
    port("75", "135", "-0.192451685667038", "2.1", "0.776850759983063"), // 11050
    port("135", "195", "-0.769009351730347", "2.1", "0.221710324287415"), // 11058
    port("195", "255", "-0.568317711353302", "2.1", "-0.563321232795715"), // 11066
    port("255", "315", "0.21079309284687", "2.1", "-0.771934330463409"), // 11074
    port("315", "360", "0.772427141666412", "2.1", "-0.208957776427269"), // 11082
    port("0", "15", "0.772427141666412", "2.1", "-0.208957776427269"), // 11090
];

// game/var/objcustom.cfg:22892–22957, ShotPoints.
#[rustfmt::skip]
const TURTOW: [Port; 8] = [
    port("0", "90", "0.827825307846069", "2.09999918937683", "0.37733918428421"), // 22893
    port("0", "90", "0.36610472202301", "2.09999918937683", "0.818323791027069"), // 22901
    port("90", "180", "-0.384979486465454", "2.09999918937683", "0.860144853591919"), // 22909
    port("90", "180", "-0.83969521522522", "2.09999918937683", "0.392649412155151"), // 22917
    port("180", "270", "-0.839402914047241", "2.09999918937683", "-0.39357128739357"), // 22925
    port("180", "270", "-0.387803614139557", "2.09999918937683", "-0.831642150878906"), // 22933
    port("270", "360", "0.382334232330322", "2.09999918937683", "-0.842543244361878"), // 22941
    port("270", "360", "0.8376704454422", "2.09999918937683", "-0.401038378477097"), // 22949
];

// game/var/objcustom.cfg:25717–25798, ShotPoints.
#[rustfmt::skip]
const RUSTOW: [Port; 10] = [
    port("0", "29.5", "0.901947319507599", "1.54999959468842", "0.148907124996185"), // 25718
    port("29.5", "65.5", "0.624919950962067", "1.54999959468842", "0.629940688610077"), // 25726
    port("65.5", "101.5", "0.147123098373413", "1.54999959468842", "0.910024762153625"), // 25734
    port("101.5", "137.5", "-0.415583193302155", "1.54999959468842", "0.827030539512634"), // 25742
    port("137.5", "173.5", "-0.793822646141052", "1.54999959468842", "0.404450386762619"), // 25750
    port("173.5", "209.5", "-0.888525724411011", "1.54999959468842", "-0.14225235581398"), // 25758
    port("209.5", "245.5", "-0.624097466468811", "1.54999959468842", "-0.618333637714386"), // 25766
    port("245.5", "281.5", "-0.146576195955276", "1.54999959468842", "-0.912721574306488"), // 25774
    port("281.5", "317.5", "0.417726099491119", "1.54999959468842", "-0.806582272052765"), // 25782
    port("317.5", "360", "0.806181073188782", "1.54999959468842", "-0.416887164115906"), // 25790
];

// game/var/objcustom.cfg:42466–42499, ShotPoints.
#[rustfmt::skip]
const PORPOR: [Port; 4] = [
    port("0", "90", "-0.312434196472168", "2.79141807556152", "1.70925521850586"), // 42467
    port("90", "180", "-1.69663715362549", "2.80657362937927", "1.70360565185547"), // 42475
    port("180", "270", "-1.68415832519531", "2.79621171951294", "0.321624755859375"), // 42483
    port("270", "360", "-0.304676055908203", "2.78664422035217", "0.336208343505859"), // 42491
];

// country.script:4171–4187, unit.script:2158–2163,2227–2232.
fn ports(sid: &str) -> &'static [Port] {
    match sid {
        "eurtow" => &EURTOW,
        "turtow" => &TURTOW,
        "rustow" => &RUSTOW,
        "porpor" => &PORPOR,
        _ => &[],
    }
}

/// Сектора не пересекаются. Две соседние записи turtow с одинаковым
/// интервалом обе участвуют в выборе (objcustom.cfg:22893–22956).
fn candidates(ports: &[Port], delta: V2) -> u32 {
    let Some(i) = ports.iter().position(|p| contains(p.sector, delta)) else {
        return 0;
    };
    let mut mask = 1 << i;
    if ports
        .get(i + 1)
        .is_some_and(|p| p.sector == ports[i].sector)
    {
        mask |= 1 << (i + 1);
    }
    mask
}

pub(super) fn can_acquire(sid: &str, delta: V2) -> bool {
    // misc.script:5963–5973. Без записей предикат поиска возвращает True,
    // но тег атаки дополнительно требует shotCount > 0 (ontagstates.inc:388,430).
    let table = ports(sid);
    table.is_empty() || candidates(table, delta) != 0
}

#[derive(Clone, Copy)]
pub(crate) struct Volley {
    pub building: BuildingId,
    pub base: V2,
    pub base_y: Fx,
    pub dest_y: Fx,
    ports: &'static [Port],
    mask: u32,
}

impl Volley {
    pub(super) fn prepare(w: &World, building: BuildingId, aim: V2, dest_y: Fx) -> Option<Self> {
        let b = &w.buildings[building.index as usize];
        let ports = ports(&w.building_classes[b.class as usize].sid);
        let base = b.pos();
        let mask = candidates(ports, aim - base);
        (mask != 0).then(|| Self {
            building,
            base,
            base_y: w.map.surface_height_at(base),
            dest_y,
            ports,
            mask,
        })
    }

    /// weapon.script:625–646,1086–1119. При попадании разброса точно
    /// на границу сохраняем исходный список (N-K-shotpoints-building §7).
    pub(crate) fn adjust(&mut self, dest: V2) {
        let mask = candidates(self.ports, dest - self.base);
        if mask != 0 {
            self.mask = mask;
        }
    }

    /// weapon.script:650–668,1053–1065,1116–1133. Корень получает S,
    /// потомки с флагом берут абсолютную позицию владельца.
    pub(crate) fn select(self, w: &mut World, weapon: u16, dest: V2) -> TowerShot {
        let index = choose(self.mask, crate::projectile::random_unit(w));
        let port = self.ports[index];
        let base_y = if weapon == crate::weapon::W_PPOINTTTOW && self.base_y < Fx::ZERO {
            Fx::lit("0.05")
        } else {
            self.base_y
        };
        TowerShot {
            building: self.building,
            weapon,
            port: index as u8,
            start: self.base + port.offset,
            height: base_y + port.height,
            dest,
        }
    }
}
