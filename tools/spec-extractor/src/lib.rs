//! Экстрактор спецификаций юнитов из оригинальных скриптов Cossacks 3 (веха M0).
//!
//! Вход: `data/scripts/lib/unit.script` (мастер-`case objprop.sid of`) и
//! `data/scripts/dmscript.global` (числовые значения констант `gc_*`).
//! Выход: `data::SpecDb` (RON). Карта аргументов Set*-вызовов — в README.md.

pub mod acl;
pub mod buildings;
pub mod eval;
pub mod extract;
pub mod formations;
pub mod lex;
pub mod objcustom;
pub mod patternlib;
pub mod props;
pub mod starting;
pub mod tga;
pub mod upgrades;
pub mod wallcustom;

pub use extract::{extract_from_sources, extract_game, nation_of, MERCENARY_SIDS};

use anyhow::Context;
use std::path::Path;

/// Спеки зданий: те же блоки `_unit_InitBase`, но за мастер-case
/// (см. [`buildings`]), плюс маски занятости из `.prop` ([`props`]).
pub fn extract_buildings(game_dir: &Path) -> anyhow::Result<data::BuildingDb> {
    let scripts = game_dir.join("data").join("scripts");
    let unit = extract::read_lossy(&scripts.join("lib").join("unit.script"))?;
    let global = extract::read_lossy(&scripts.join("dmscript.global"))?;
    let mut consts = eval::parse_global_consts(&global);
    let toks = lex::tokenize(&unit);
    // `const default = -1;` и прочие константы шапки `_unit_InitBase`
    // объявлены до мастер-case, но действуют и в блоках зданий.
    if let Some(case_start) = extract::find_master_case(&toks) {
        extract::collect_inline_consts(&toks[..case_start], &mut consts);
    }
    let mut db = buildings::extract(&toks, &consts).context("разбор блоков зданий unit.script")?;
    wallcustom::attach(game_dir, &mut db)?;
    // Точка выхода юнита — не в скриптах, а в описании объекта:
    // `data/game/var/objcustom.cfg`, ПОСЛЕДНЯЯ запись `ExitPoints`
    // (doprogressorders.inc:256-258).
    let custom = objcustom::read(game_dir);
    // Маска `.prop` и `objcustom.cfg` — свойства ОБЪЕКТА, не нации: файл один
    // на sid. Национальная развилка живёт только в скриптах (см.
    // [`buildings`]), поэтому здесь ключ разбирается, а не используется.
    for ((_cid, sid), spec) in db.buildings.iter_mut() {
        spec.mask = props::mask_for(game_dir, sid);
        // Угол крена — свойство ОБЪЕКТА (`directionupproperty` из `.prop`), как
        // и маска; национальной развилки у него нет (файл один на sid).
        spec.roll_deg = props::roll_for(game_dir, sid);
        // Короб коллизии (`collisionmeshproperty`) — тоже свойство ОБЪЕКТА.
        // Ядру из него нужны только `miny`/`maxy`: план держит маска, а
        // высота нужна «пробою» снаряда (`sim::impact`, кирпич N-K142).
        spec.aabb = props::aabb_for(game_dir, sid);
        let obj = custom.get(sid.as_str());
        match obj.and_then(|o| o.exit.as_ref()) {
            Some(e) => {
                spec.exit_point = Some([e.x, e.z]);
                // Предпоследняя точка — только для угла выхода «из двери
                // наружу» (`eCount > 1`, unit.script:4446-4451).
                spec.exit_point_prev = e.prev;
                // Весь коридор выхода (`unit-birth-exit.md` §3.1).
                spec.exit_points = e.all.clone();
                if !e.exact {
                    spec.notes
                        .push("ExitPoints: координата округлена до сотых".into());
                }
            }
            None => spec.notes.push(
                "ExitPoints: секции нет в objcustom.cfg — юнит рождается в центре здания".into(),
            ),
        }
        // Ручные точки строителя подавляют обход контура маски
        // (`builderCount <> 0`, player.script:1143-1144).
        spec.builder_points = obj.map(|o| o.builder_points.clone()).unwrap_or_default();
        // Точка сдачи ресурса — «дверь склада»: по ней выбирается ближайший
        // склад (unit.script:9591), туда идёт крестьянин (:9626, :9642) и там
        // засчитывается сдача (:9702-9705).
        spec.resource_point = obj.and_then(|o| o.resource_point);
    }
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::extract_from_sources;

    const FIXTURE_GLOBAL: &str = "// constants\nsection.begin\n   gc_obj_weapon_kind_pike = 1;\n   gc_obj_weapon_kind_sword = 2;\n   gc_obj_material_body = 1;\n   gc_obj_material_woodwall = 6;\n   gc_obj_usage_lightinfantry = 20;\n   gc_obj_radius_horse = 15;\n   gc_resource_type_gold = 4;\n   gc_time_to_frames = 32;\n   gc_obj_foodperunit = 30;\nsection.end\n";

    const FIXTURE_UNIT: &str = r#"
procedure _unit_InitBase(incid, inid : Integer);
   const default = -1;
   const cWalkIntervalInf = 1.25;
   begin
      case objprop.sid of
         'pikeman', 'pikemanpol' : begin
            objbase.maxhp := 90;
            SetObjBaseWeapon(objprop, objbase, 0, 8, 0, 35, 100, 0, 100000, gc_obj_weapon_kind_pike, True);
            SetObjBasePrice(objbase, 25, 0, 0, 3, 20, 0);
            SetObjBaseProtection(objbase, 3, 2, 4, 210, {7}6, 40);
            SetObjBaseMaterialCanKill(objprop, gc_obj_material_body, gc_obj_material_body, gc_obj_material_woodwall, 0, 0, 0);
            SetObjBaseSearchBuildVisionScore(objprop, objbase, 700, 4.5*gc_time_to_frames, 1, 10);
            objprop.bstandground := True;
            objprop.usage := gc_obj_usage_lightinfantry;
            objprop.aiforce := 10;
            objprop.walkintervalfactor := cWalkIntervalInf;
            case nation of
               'pol' : begin
                  objbase.maxhp := 95;
                  SetObjBasePrice(objbase, 25, 0, 0, 1, 0, 0);
               end;
            end;
         end;
         'archerdip' : begin
            objbase.maxhp := 40;
            SetObjBasePrice(objbase, 20, 2, 0, 1, 0, 0);
            SetObjBaseSearchBuildVisionScore(objprop, objbase, 800, 1.5*32, 2, 15);
            if (bmercenary) then
            begin
               objbase.maxhp := 20;
               SetObjBasePrice(objbase, 0, 0, 0, 15, 0, 0);
               SetObjBaseSearchBuildVisionScore(objprop, objbase, 650, 40, 1, 1);
               objprop.costpercent := 100.5;
               objprop.bmercenary := True;
            end
            else
            objprop.aiforce := 2;
         end;
         'bagpiper', 'drummer18' : begin
            objbase.maxhp := 100;
            if (objprop.sid='bagpiper') then
            objprop.usage := gc_obj_usage_lightinfantry
            else
            objprop.aiforce := 4;
         end;
         'merc' : begin
            objbase.maxhp := 55;
            objprop.radius := _misc_PixelsToTiles(gc_obj_radius_horse);
            objprop.explradius := _misc_PixelsToTiles(objprop.vision); // нерезолвится
            var weapInd : Integer = 1;
            SetObjBaseWeapon(objprop, objbase, weapInd, 12, 150, 400, 800, 0, 100000, gc_obj_weapon_kind_sword, True);
            SetObjBaseWeapon(objprop, objbase, weapInd, 14, default, default, 900, default, default, default, True);
            objprop.weapon[weapInd].weaponsid := 'SHOTMUSKET';
            objprop.weapon[weapInd].cost[gc_resource_type_gold] := 2;
            objprop.consume[gc_resource_type_gold] := floor(gc_obj_foodperunit*1.5);
            objprop.weapon[0].attmask := objprop.weapon[0].attmask or (1 shl gc_obj_material_body);
            objprop.weapon[0].attmask := objprop.weapon[0].attmask or (1 shl gc_obj_material_woodwall);
            if (bmercenary) then
            begin
               objprop.aiforce := 2;
            end
            else
            objprop.aiforce := 3;
         end;
         else
         bCheckBuilding := True;
      end;
   end;
"#;

    /// Национальная вариация — не пометка, а числа: `case nation of` выбирается
    /// по трём последним символам sid (unit.script:621-623).
    #[test]
    fn nation_branch_is_applied_per_sid() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        assert_eq!(db.units.len(), 6);
        // 'pikeman' -> nation 'man', ни одна метка не совпала: база
        assert_eq!(db.units["pikeman"].maxhp, 90);
        assert_eq!(db.units["pikeman"].price, vec![25, 0, 0, 3, 20, 0]);
        // 'pikemanpol' -> nation 'pol': ветка применена поверх базы
        assert_eq!(db.units["pikemanpol"].maxhp, 95);
        assert_eq!(db.units["pikemanpol"].price, vec![25, 0, 0, 1, 0, 0]);
        // общая часть ветки (не перекрытая нацией) остаётся
        assert_eq!(db.units["pikemanpol"].protection, vec![3, 2, 4, 210, 6, 40]);
        // пометок о пропуске ветвления больше нет — ветка разобрана
        assert!(db.units["pikemanpol"].notes.is_empty());
        assert!(db.units["pikeman"].notes.is_empty());
    }

    /// `if (bmercenary)`: список наёмничьих sid зашит в unit.script:613-614.
    #[test]
    fn mercenary_branch_is_applied_by_sid_list() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        let a = &db.units["archerdip"];
        assert_eq!(a.maxhp, 20);
        assert_eq!(a.price, vec![0, 0, 0, 15, 0, 0]);
        assert_eq!(a.extra["buildtime"], 40);
        assert_eq!(a.extra_named["costpercent"], "100.5");
        assert_eq!(a.extra["bmercenary"], 1);
        // else не применён: движок берёт ровно одну ветку. Присваивания aiforce
        // в наёмничьей ветке нет — значит ЯВНЫЙ ноль по умолчанию (спека §6.2).
        assert_eq!(a.extra["aiforce"], 0);
        assert!(a.notes.is_empty());
        assert_eq!(super::nation_of("archerdip"), "dip");
        assert!(super::MERCENARY_SIDS.contains(&"archerdip"));
    }

    /// `if (objprop.sid='bagpiper')` — sid ветки известен, обе половины
    /// раздаются по своим юнитам.
    #[test]
    fn sid_condition_selects_branch() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        assert_eq!(db.units["bagpiper"].extra["usage"], 20);
        // Ветка bagpiper aiforce не трогает — явный ноль (спека §6.2).
        assert_eq!(db.units["bagpiper"].extra["aiforce"], 0);
        assert_eq!(db.units["drummer18"].extra["aiforce"], 4);
        assert!(!db.units["drummer18"].extra.contains_key("usage"));
    }

    #[test]
    fn pikeman_base_values() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        let p = &db.units["pikeman"];
        assert_eq!(p.maxhp, 90);
        assert_eq!(p.price, vec![25, 0, 0, 3, 20, 0]);
        // комментарий {7} внутри аргументов выброшен
        assert_eq!(p.protection, vec![3, 2, 4, 210, 6, 40]);
        assert_eq!(p.material_can_kill, vec![1, 1, 6, 0, 0, 0]);
        assert_eq!(p.weapons.len(), 1);
        let w = &p.weapons[0];
        assert_eq!(w.args, vec![0, 8, 0, 35, 100, 0, 100000]);
        assert_eq!(w.kind, "gc_obj_weapon_kind_pike");
        assert!(w.flag);
        // gc_* и локальные константы резолвятся
        assert_eq!(p.extra["usage"], 20);
        assert_eq!(p.extra["aiforce"], 10);
        assert_eq!(p.extra["bstandground"], 1);
        assert_eq!(p.extra["searchradius"], 700);
        assert_eq!(p.extra["buildtime"], 144); // 4.5*32 — рационально, без float
        assert_eq!(p.extra["vision"], 1);
        assert_eq!(p.extra["score"], 10);
        // нецелое — строкой
        assert_eq!(p.extra_named["walkintervalfactor"], "1.25");
    }

    #[test]
    fn weapon_merge_locals_and_if_else() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        let m = &db.units["merc"];
        // повторный SetObjBaseWeapon с default(-1) не затирает старые значения
        assert_eq!(m.weapons.len(), 1);
        let w = &m.weapons[0];
        assert_eq!(w.args, vec![1, 14, 150, 400, 900, 0, 100000]);
        assert_eq!(w.kind, "gc_obj_weapon_kind_sword");
        // локальная weapInd=1 резолвится в индексах путей
        assert_eq!(m.extra_named["weapon[1].weaponsid"], "SHOTMUSKET");
        assert_eq!(m.extra["weapon[1].cost[4]"], 2);
        assert_eq!(m.extra["consume[4]"], 45); // floor(30*1.5)
                                               // 'merc' не в списке наёмников -> взят else
        assert_eq!(m.extra["aiforce"], 3);
        assert!(m.notes.is_empty(), "{:?}", m.notes);
    }

    /// Цепочка `attmask := attmask or (1 shl material)` НАКАПЛИВАЕТСЯ, а не
    /// схлопывается в последнее присваивание (unit.script:944-945; дефект D4
    /// `weapon-slots.md` §8.3). Ожидание: `body|woodwall` = 2 | 64 = 66.
    #[test]
    fn attmask_chain_accumulates() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        let m = &db.units["merc"];
        assert_eq!(m.extra["weapon[0].attmask"], 66);
        assert!(!m.extra_named.contains_key("weapon[0].attmask"));
    }

    #[test]
    fn pixels_to_tiles_resolved_as_px() {
        let db = extract_from_sources(FIXTURE_UNIT, FIXTURE_GLOBAL).unwrap();
        let m = &db.units["merc"];
        // _misc_PixelsToTiles(конст-выражение) -> целые пиксели в `<key>_px`
        assert_eq!(m.extra["radius_px"], 15);
        assert!(!m.extra_named.contains_key("radius"));
        // нерезолвящийся аргумент — по-прежнему исходным текстом
        assert!(m.extra_named["explradius"].contains("_misc_PixelsToTiles"));
    }
}
