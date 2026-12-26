//! `sumkills` — счётчик фрагов панели выделения (`icons.kills`).
//!
//! Оригинал: `data/gui/menu.inc/showunitcontrol.inc`. Накопитель объявлен
//! нулём в начале пересборки панели (`var sumkills : Integer`, `:199`) и
//! набирается ДВУМЯ проходами подряд:
//!
//! 1. по выделенным ОТРЯДАМ игрока (`:309-352`);
//! 2. по `gSelectedObjects` — одиночкам и зданиям (`:364-386`).
//!
//! **Странность оригинала, перенесённая буквально.** Проверка
//! `if (selsquadcount=1) then <прибавить> else sumkills := 0` (`:339-350`)
//! стоит ВНУТРИ отрядного цикла, а счётчик `selsquadcount` растёт в том же
//! цикле (`:314`). Поэтому второй же выделенный отряд обнуляет всё
//! накопленное, а третий и последующие обнуляют уже ноль. Зато второй проход
//! идёт ПОСЛЕ отрядного — одиночки и здания прибавляются к сумме всегда,
//! сколько бы отрядов ни было выделено.
//!
//! Что не входит в отрядный цикл: водные отряды (`_squad_IsWaterSquad`,
//! `:312`) — они пропускаются ДО инкремента `selsquadcount`, значит не
//! мешают соседнему сухопутному отряду остаться единственным.
//!
//! Рисуется всё это под гейтом `sumkills > 0` (`:796`): при нуле нет ни
//! иконки, ни числа.

use sim::{BuildingId, Target, UnitId, World};

/// Выделенный отряд глазами правила (`:309-352`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SquadKills {
    /// `_squad_IsWaterSquad(ptmpsquad)` (`:312`, тело — squad.script:743-752):
    /// водный отряд пропускается вместе с инкрементом `selsquadcount`.
    pub water: bool,
    /// `hp>0 and not bdead` у ПРЕДСТАВИТЕЛЯ отряда (`:316-317`). Представитель
    /// — последний юнит списка (`_unit_GetSquadUnit`, unit.script:9940-9946).
    /// Мёртвый представитель гасит ВЕСЬ блок: отряд не прибавит фрагов, но и
    /// не обнулит накопленное, хотя `selsquadcount` уже вырос.
    pub rep_alive: bool,
    /// `TObj(pobjtmp).kill` каждого члена отряда (`:341-347`).
    pub members: Vec<u32>,
}

/// Объект `gSelectedObjects` глазами правила (`:364-386`) — одиночный юнит
/// (в отряде не состоящий, control.script:453-454) или здание.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SingleKills {
    /// `hp>0 and not bdead` (`:370`).
    pub alive: bool,
    /// `TObj(pobj).kill` (`:386`).
    pub kills: u32,
}

/// Правило суммирования целиком. `squads` — выделенные отряды в порядке
/// `gPlayer[plInd].squads` (`:309`), `singles` — содержимое
/// `gSelectedObjects`.
pub fn sum_kills(squads: &[SquadKills], singles: &[SingleKills]) -> u32 {
    let mut sum: u32 = 0; // `:199`
    let mut selsquadcount: u32 = 0; // `:308`
    for sq in squads {
        if sq.water {
            continue; // `:312` — до инкремента счётчика
        }
        selsquadcount += 1; // `:314`
        if !sq.rep_alive {
            continue; // `:317` — блок пропущен целиком
        }
        if selsquadcount == 1 {
            // `:339-347`
            for k in &sq.members {
                sum = sum.saturating_add(*k);
            }
        } else {
            sum = 0; // `:349-350`
        }
    }
    for s in singles {
        if !s.alive {
            continue; // `:370`
        }
        sum = sum.saturating_add(s.kills); // `:386`
    }
    sum
}

/// Вход правила из мира: выделение клиента — плоский список юнитов плюс не
/// более одного своего здания.
///
/// Отряд считается выделенным, если в списке есть хоть один его юнит
/// (`TSquad.fSelected` у нас не хранится); суммируются при этом ВСЕ живые
/// члены отряда, как в оригинале (`TSquad.Get(j)` по всему списку, `:343`),
/// а не только попавшие в выделение.
///
/// Отряды обходятся по ВСЕМУ `World::squads` без фильтра по владельцу, тогда
/// как оригинал ходит по `gPlayer[plInd].squads` — только по своим (`:309`).
/// Сегодня разницы нет: отряд сюда попадает лишь через юнита в выделении, а
/// в выделение чужие не берутся. Если когда-нибудь появится показ чужого
/// выделения (или наблюдатель), фильтр по `sq.owner` придётся добавить.
///
/// «Мёртвые не считаются» получается само: [`World::target_kills`] отдаёт 0
/// за убранный слот, а [`World::unit`]/[`World::building`] отсеивают мёртвых
/// по `alive` и поколению.
pub fn selection_kills(w: &World, sel: &[UnitId], buildings: &[BuildingId]) -> u32 {
    let mut squads: Vec<SquadKills> = Vec::new();
    for (ind, sq) in w.squads.iter().enumerate() {
        if !sq.alive {
            continue;
        }
        let ind = ind as u16;
        let selected = sel
            .iter()
            .any(|id| w.unit(*id).is_some_and(|u| u.squad == Some(ind)));
        if !selected {
            continue;
        }
        let members: Vec<u32> = sq
            .members(w)
            .map(|id| w.target_kills(Target::Unit(id)))
            .collect();
        squads.push(SquadKills {
            water: sq
                .members(w)
                .next()
                .and_then(|id| w.unit(id))
                .is_some_and(|u| w.class_of(u).is_water()),
            // `Squad::members` уже отсеивает убранных, поэтому «представитель
            // жив» = «живые члены есть».
            rep_alive: !members.is_empty(),
            members,
        });
    }
    let mut singles: Vec<SingleKills> = Vec::new();
    for id in sel {
        let Some(u) = w.unit(*id) else {
            continue; // убранный слот: ни живости, ни фрагов
        };
        if u.squad.is_some() || w.class_of(u).is_water() {
            continue; // в `gSelectedObjects` отрядных нет (control.script:453)
        }
        singles.push(SingleKills {
            alive: true,
            kills: w.target_kills(Target::Unit(*id)),
        });
    }
    // Здания идут теми же одиночками: `sumkills` набирается одним проходом по
    // ВСЕМУ `gSelectedObjects` (`showunitcontrol.inc:364-386`), а выделенных
    // построек бывает несколько.
    for b in buildings {
        if w.building(*b).is_some() {
            singles.push(SingleKills {
                alive: true,
                kills: w.target_kills(Target::Building(*b)),
            });
        }
    }
    sum_kills(&squads, &singles)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn squad(members: &[u32]) -> SquadKills {
        SquadKills {
            water: false,
            rep_alive: true,
            members: members.to_vec(),
        }
    }

    fn single(kills: u32) -> SingleKills {
        SingleKills { alive: true, kills }
    }

    /// Один отряд — сумма фрагов ВСЕХ его членов (`:341-347`).
    #[test]
    fn single_squad_sums_its_members() {
        assert_eq!(sum_kills(&[squad(&[3, 0, 7, 1])], &[]), 11);
    }

    /// Два отряда — накопленное обнуляется (`:349-350`), потому что проверка
    /// стоит внутри цикла.
    #[test]
    fn two_squads_reset_the_sum() {
        assert_eq!(sum_kills(&[squad(&[3, 7]), squad(&[100])], &[]), 0);
        assert_eq!(
            sum_kills(&[squad(&[3]), squad(&[5]), squad(&[9])], &[]),
            0,
            "третий обнуляет уже ноль"
        );
    }

    /// Одиночки прибавляются в любом случае: их проход идёт ПОСЛЕ отрядного
    /// (`:364-386`), обнуление до него не дотягивается.
    #[test]
    fn singles_add_regardless_of_squad_count() {
        assert_eq!(sum_kills(&[], &[single(4), single(6)]), 10);
        assert_eq!(sum_kills(&[squad(&[3])], &[single(4)]), 7);
        assert_eq!(
            sum_kills(&[squad(&[3]), squad(&[5])], &[single(4)]),
            4,
            "отряды обнулились, одиночка прибавился"
        );
    }

    /// Водный отряд в цикл не входит (`:312`) и не отнимает у сухопутного
    /// право быть первым.
    #[test]
    fn water_squad_is_skipped_entirely() {
        let water = SquadKills {
            water: true,
            rep_alive: true,
            members: vec![50],
        };
        assert_eq!(sum_kills(&[water.clone(), squad(&[3, 4])], &[]), 7);
        assert_eq!(sum_kills(&[squad(&[3, 4]), water], &[]), 7);
    }

    /// Мёртвые не считаются: у отряда с мёртвым представителем блок
    /// пропускается целиком (`:317`) — ни прибавки, ни обнуления, хотя
    /// `selsquadcount` уже вырос; мёртвый одиночка отсекается гейтом `:370`.
    #[test]
    fn dead_objects_do_not_count() {
        let dead_rep = SquadKills {
            water: false,
            rep_alive: false,
            members: vec![9, 9],
        };
        assert_eq!(
            sum_kills(std::slice::from_ref(&dead_rep), &[]),
            0,
            "фраги не прибавлены"
        );
        assert_eq!(
            sum_kills(&[dead_rep, squad(&[5])], &[]),
            0,
            "живой отряд стал вторым по счёту и обнулил накопленное"
        );
        let dead_single = SingleKills {
            alive: false,
            kills: 8,
        };
        assert_eq!(sum_kills(&[], &[dead_single, single(2)]), 2);
    }

    /// Гейт отрисовки (`:796`): ноль — ни иконки, ни числа.
    #[test]
    fn zero_hides_the_row() {
        assert_eq!(sum_kills(&[squad(&[0, 0])], &[single(0)]), 0);
        assert_eq!(sum_kills(&[], &[]), 0);
    }

    // ---- сбор входа из мира ---------------------------------------------

    use sim::squad::Squad;
    use sim::{Fx, Map, V2};

    /// Отряд-заготовка: правило читает у него только `alive` и список членов.
    fn make_squad(w: &mut World, soldiers: Vec<UnitId>) -> u16 {
        w.squads.push(Squad {
            alive: true,
            owner: 0,
            kind: sim::FormationKind::Line,
            formation: 0,
            base_count: soldiers.len() as u32,
            soldiers: soldiers.clone(),
            officer: None,
            drummer: None,
            dir: V2::new(Fx::from_num(0), Fx::from_num(1)),
            grid: Vec::new(),
            need_rebuild: false,
            stand_ground: false,
            aggressive: false,
            hold: false,
            hold_progress: 0,
            moving: false,
            bonus: [0; 4],
        });
        let ind = (w.squads.len() - 1) as u16;
        for id in soldiers {
            if let Some(u) = w.units.get_mut(id.index as usize) {
                u.squad = Some(ind);
            }
        }
        ind
    }

    fn spawn(w: &mut World, x: i64, kills: u16) -> UnitId {
        let id = w.spawn(0, 0, V2::new(Fx::from_num(x), Fx::from_num(10)));
        w.units[id.index as usize].kills = kills;
        id
    }

    /// Полный проход по миру: один отряд суммируется, второй обнуляет, а
    /// одиночка прибавляется поверх обнуления.
    #[test]
    fn selection_kills_reads_squads_and_singles() {
        let mut w = World::new(2, Map::open(64, 64), sim::scenario::m1_classes());
        let a1 = spawn(&mut w, 10, 3);
        let a2 = spawn(&mut w, 11, 4);
        let b1 = spawn(&mut w, 20, 50);
        let lone = spawn(&mut w, 30, 6);
        make_squad(&mut w, vec![a1, a2]);
        make_squad(&mut w, vec![b1]);

        assert_eq!(selection_kills(&w, &[a1, a2], &[]), 7, "один отряд");
        assert_eq!(selection_kills(&w, &[lone], &[]), 6, "одиночка");
        assert_eq!(
            selection_kills(&w, &[a1, lone], &[]),
            13,
            "отряд + одиночка"
        );
        assert_eq!(
            selection_kills(&w, &[a1, b1], &[]),
            0,
            "два отряда обнуляют накопленное"
        );
        assert_eq!(
            selection_kills(&w, &[a1, b1, lone], &[]),
            6,
            "одиночка прибавляется после обнуления"
        );
    }

    /// Здание — такой же объект `gSelectedObjects` (`:386` читает `kill`
    /// через `_unit_GetTObj`, не различая юнит и здание): башня со счётчиком
    /// показывает свои фраги, снесённая — ничего.
    #[test]
    fn selected_building_adds_its_own_kills() {
        use sim::building::{BuildingClass, Footprint};
        let tower = BuildingClass::simple("eurtow", 2000, Footprint::rect(2, 2));
        let mut w = World::new(1, Map::open(64, 64), Vec::new()).with_building_classes(vec![tower]);
        let b = w
            .place_building(0, 0, Map::tile_center(10, 10))
            .expect("башня поставлена");
        w.buildings[b.index as usize].kills = 5;
        assert_eq!(selection_kills(&w, &[], &[b]), 5);
        w.buildings[b.index as usize].alive = false;
        assert_eq!(selection_kills(&w, &[], &[b]), 0, "снесённая не считается");
    }

    /// Отряд суммируется ЦЕЛИКОМ, даже если в выделении один его юнит
    /// (`TSquad.Get(j)` по всему списку, `:343`), а убитый член выпадает сам —
    /// [`World::target_kills`] отдаёт за него 0.
    #[test]
    fn whole_squad_counts_and_the_dead_drop_out() {
        let mut w = World::new(2, Map::open(64, 64), sim::scenario::m1_classes());
        let a1 = spawn(&mut w, 10, 3);
        let a2 = spawn(&mut w, 11, 4);
        make_squad(&mut w, vec![a1, a2]);
        assert_eq!(
            selection_kills(&w, &[a1], &[]),
            7,
            "выделен один — сумма вся"
        );
        w.kill(a2);
        assert_eq!(selection_kills(&w, &[a1], &[]), 3, "павший не считается");
        assert_eq!(
            selection_kills(&w, &[a2], &[]),
            0,
            "выделение из одного мертвеца не выделяет отряд"
        );
    }
}
