//! Визуальные СТАДИИ здания: недострой в лесах, готовое, руины
//! (`docs/spec/construction-visual.md` §5, §11.5, §12.5;
//! `docs/spec/world-effects.md` §3.1-3.2).
//!
//! Здесь — чистое правило «прогресс → меш корпуса, меш ребёнка, материал
//! ребёнка». Ни ассетов, ни Bevy: рендер (`crates/client/src/buildings/`)
//! только исполняет это решение.
//!
//! Сроков РУИН здесь нет и быть не должно (кирпич N-R1-d2): стадию `_death1`
//! → `_death2` и снос ведёт ядро тиками мира ([`sim::ruins`]), потому что теми
//! же тиками освобождаются клетки футпринта. Клиенту остаётся имя меша по
//! номеру стадии из [`sim::Ruin`] — [`body_mesh_name`].
//!
//! # Откуда числа
//!
//! Стадию считает `_unit_ControlBuildProgress` (`unit.script:6574-6608`):
//!
//! ```pascal
//! newprogress := hp / objbase.maxhp;            // 6583-6584
//! if newprogress > buildprogress then           // 6589 — ХРАПОВИК, вниз не идёт
//!    buildprogress := newprogress;
//! if hp >= maxhp then SetTagStates(essential_none or visual_none)  // 6591-6592
//! else stage := floor(buildprogress*4);         // 6596 — 0,1,2,3
//! ```
//!
//! А меши по стадии подставляет `building.inc/ontagstates.inc:240-262`:
//!
//! ```pascal
//! case iVisual of visual_stage_0..3 : stage := 1..4; end;   // 241-246
//! if bwall then stage := 1 + stage div 3;                   // 247-248 — у стен ТОЛЬКО 1 и 2
//! actor := LODActorName + IntToStr(stage);                  // 250
//! SetGameObjectActorName(myHnd, actor+'.mesh');             // 251
//! if (ДетейБольшеНуля) and (not bgate) then begin           // 253
//!    child := Child(myHnd, 0);                              // 255
//!    SetGameObjectActorName(child, actor+'a.mesh');         // 256
//!    SetGameObjectMaterialName(child, 'scaffold');          // 257 — БЕЗ зимнего суффикса
//!    SetGameObjectVisible(child, True);                     // 258
//! end;
//! ```
//!
//! Обратите внимание на две вещи, на которых легко ошибиться:
//!
//! 1. **Номер стадии в скрипте 1-based** (`1..4`), а [`BuildStage::Under`]
//!    хранит индекс 0-based (суффикс = индекс + 1). Для стены скрипт даёт
//!    номера `1..2`, то есть индексы `0..1` — см. [`body_stage`].
//! 2. **Зимнего материала лесов не бывает.** `scaffoldw` в игре объявлен
//!    (`eurswaa.prop`-подобные `ausbara.prop:25-27`), но ветка стройки ставит
//!    буквальную строку `'scaffold'`; сезонный суффикс скрипт добавляет ТОЛЬКО
//!    к `detail` готового здания (`ontagstates.inc:120-121`,
//!    `construction-visual.md` §11.10 п. 5).
//!
//! # Чего у стройки НЕТ
//!
//! Ни искр, ни пыли, ни дыма, ни полоски прогресса: полный список эффектов
//! движка (`data/pfx/fx.tree`) «строительного» не содержит вовсе, а
//! `buildingsmoke` — дым ПОВРЕЖДЕНИЯ ГОТОВОГО здания и живёт в ветке
//! `arg_obj.bbuilt` (`building.inc/nothing.inc:21-82`), у недостроя эта ветка
//! не исполняется (`construction-visual.md` §4.6, §5.2). Поэтому в этом модуле
//! нет и не должно быть ни одной функции про эффекты стройки.

use importer::BuildStage;

/// Сколько стадий недостроя у обычного здания: `floor(progress*4)` даёт 0..3
/// (`unit.script:6596`).
pub const UNDER_STAGES: u8 = 4;

/// Стадия недостроя ОБЫЧНОГО здания: `floor(progress*4)`, зажатая в 0..3
/// (`unit.script:6596`). Вход — `Building::build_progress` ядра, храповик:
/// подбитый недострой назад по стадиям не разбирается
/// (`world-effects.md` §5 п. 2).
pub fn under_stage(progress: f32) -> u8 {
    let s = (progress * 4.0).floor();
    if s.is_nan() {
        return 0;
    }
    s.clamp(0.0, (UNDER_STAGES - 1) as f32) as u8
}

/// Номер меша стадии у СТЕНЫ (1-based, как в скрипте): `1 + stage div 3`,
/// где `stage` — тоже 1-based номер `1..4` из `case iVisual`
/// (`ontagstates.inc:242-248`). Отсюда `1,2 → 1` и `3,4 → 2`: `<actor>1` на
/// ПЕРВУЮ половину прогресса, `<actor>2` — на ВТОРУЮ, порог 0.5.
///
/// Наш `under_stage` 0-based, поэтому в формулу он входит с +1 — на этом
/// круг 1 задачи N-C7 и ошибся (порог уехал на 0.75).
///
/// Проверено по данным: `eurswa_v1.actor` перечисляет `eurswa_v1.mesh`,
/// `eurswa_v11.mesh`, `eurswa_v12.mesh` — стадий именно две, тогда как у
/// обычного здания (`ausbar.actor`) их четыре.
pub fn wall_stage_number(progress: f32) -> u8 {
    1 + (under_stage(progress) + 1) / 3
}

/// Визуальный вариант КОРПУСА здания.
///
/// * `built` — `TObj.bbuilt`: готовое здание берёт меш без суффикса, какой бы
///   ни был `hp` (ремонт стадий не возвращает, §11.10 п. 6);
/// * `wall` — `objprop.bwall` (у ворот он тоже True, `extracted/buildings.ron`:
///   у `eursga` в `extra` лежат и `bwall`, и `bgate`), от него зависит ЧИСЛО
///   стадий, а не наличие лесов.
pub fn body_stage(progress: f32, built: bool, wall: bool) -> BuildStage {
    if built {
        return BuildStage::Finished;
    }
    if wall {
        // Скриптовый номер 1..2 → индекс варианта 0..1 (суффикс = индекс + 1).
        BuildStage::Under(wall_stage_number(progress) - 1)
    } else {
        BuildStage::Under(under_stage(progress))
    }
}

/// Есть ли у здания ребёнок-довесок (леса недостроя, детализация готового,
/// обломки руин) — `ontagstates.inc:253`: нужен объявленный авточайлд и НЕ
/// ворота.
///
/// У стен `autochildrenproperty` в `.prop` нет вовсе (проверено по
/// `eurswa_01.prop`/`eurswa_07.prop`), поэтому `GetGameObjectCountChildByHandle`
/// у них 0 и вся ветка лесов пропускается; у ворот она отключена явным
/// `not bgate` (`construction-visual.md` §11.10 п. 9). Для остальных зданий
/// «есть ли довесок» решает наличие attach-актёра на диске — это уже забота
/// импортёра.
pub fn has_child(wall: bool, gate: bool) -> bool {
    !wall && !gate
}

/// Имя меша варианта в актёре: `<actor><суффикс>.mesh` (`ontagstates.inc:250`,
/// `:273`). Нужно, чтобы проверять по ЖИВЫМ файлам игры, что стадия, которую
/// выбрало правило, в актёре действительно есть.
pub fn body_mesh_name(actor: &str, stage: BuildStage) -> String {
    format!("{actor}{}.mesh", suffix(stage))
}

/// Имя меша ребёнка-довеска: тот же суффикс плюс `a`
/// (`ontagstates.inc:256`, `:284`).
pub fn child_mesh_name(actor: &str, stage: BuildStage) -> String {
    format!("{actor}{}a.mesh", suffix(stage))
}

/// Материал ребёнка на этом варианте: леса/детализация/обломки
/// ([`BuildStage::child_material`] импортёра — здесь только пересылка, чтобы
/// правило «прогресс → материал» читалось целиком в одном месте).
pub fn child_material(stage: BuildStage) -> &'static str {
    stage.child_material()
}

/// Суффикс имени варианта: `""` у готового, `1..4` у недостроя,
/// `_death1/_death2` у руин.
fn suffix(stage: BuildStage) -> String {
    match stage {
        BuildStage::Finished => String::new(),
        BuildStage::Under(s) => format!("{}", s + 1),
        BuildStage::Ruin(s) => format!("_death{}", s + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `world-effects.md` §8 п. 1: пороги стадий — `floor(progress*4)`,
    /// зажатые в 0..3; меш = `<actor><stage+1>`.
    #[test]
    fn stage_thresholds_of_a_regular_building() {
        let cases = [
            (0.0_f32, 0u8, "ausbar1.mesh"),
            (0.0001, 0, "ausbar1.mesh"),
            (0.249, 0, "ausbar1.mesh"),
            (0.25, 1, "ausbar2.mesh"),
            (0.4999, 1, "ausbar2.mesh"),
            (0.5, 2, "ausbar3.mesh"),
            (0.749, 2, "ausbar3.mesh"),
            (0.75, 3, "ausbar4.mesh"),
            (0.999, 3, "ausbar4.mesh"),
        ];
        for (p, stage, mesh) in cases {
            assert_eq!(under_stage(p), stage, "прогресс {p}");
            let s = body_stage(p, false, false);
            assert_eq!(s, BuildStage::Under(stage));
            assert_eq!(body_mesh_name("ausbar", s), mesh);
            assert_eq!(
                child_mesh_name("ausbar", s),
                mesh.replace(".mesh", "a.mesh")
            );
            assert_eq!(child_material(s), "scaffold", "недострой — всегда леса");
        }
        // Готовое здание: меш без суффикса и материал детализации, при любом hp.
        let done = body_stage(1.0, true, false);
        assert_eq!(done, BuildStage::Finished);
        assert_eq!(body_mesh_name("ausbar", done), "ausbar.mesh");
        assert_eq!(child_mesh_name("ausbar", done), "ausbara.mesh");
        assert_eq!(child_material(done), "detail");
        assert_eq!(
            body_stage(0.3, true, false),
            BuildStage::Finished,
            "bbuilt сильнее прогресса: ремонт стадий не возвращает (§11.10 п. 6)"
        );
        // Порченый вход не роняет рендер.
        assert_eq!(under_stage(-1.0), 0);
        assert_eq!(under_stage(17.0), 3);
        assert_eq!(under_stage(f32::NAN), 0);
    }

    /// §8 п. 2: у стены стадий ровно две — `1 + stage div 3` по 1-based номеру
    /// `1..4`, то есть скриптовые стадии `1,2 → меш 1` и `3,4 → меш 2`. Порог
    /// ровно на середине прогресса, а не на 0.75 (промах круга 1). Индекс
    /// варианта на единицу меньше номера меша — вторая ловушка того же места.
    #[test]
    fn a_wall_has_only_two_stages() {
        assert_eq!(wall_stage_number(0.0), 1);
        assert_eq!(wall_stage_number(0.25), 1);
        assert_eq!(wall_stage_number(0.4999), 1);
        assert_eq!(wall_stage_number(0.5), 2, "порог — середина прогресса");
        assert_eq!(wall_stage_number(0.7499), 2);
        assert_eq!(wall_stage_number(0.75), 2);
        assert_eq!(wall_stage_number(0.999), 2);
        assert_eq!(body_stage(0.0, false, true), BuildStage::Under(0));
        assert_eq!(body_stage(0.9, false, true), BuildStage::Under(1));
        // Имена мешей — как в `eurswa_v1.actor` (стадий там ровно две).
        assert_eq!(
            body_mesh_name("eurswa_v1", body_stage(0.1, false, true)),
            "eurswa_v11.mesh"
        );
        assert_eq!(
            body_mesh_name("eurswa_v1", body_stage(0.5, false, true)),
            "eurswa_v12.mesh"
        );
        assert_eq!(
            body_mesh_name("eurswa_v1", body_stage(0.8, false, true)),
            "eurswa_v12.mesh"
        );
        assert_eq!(
            body_mesh_name("eurswa_v1", body_stage(1.0, true, true)),
            "eurswa_v1.mesh"
        );
        // Стадия недостроя стены НИКОГДА не выходит за два меша актёра.
        for i in 0..=1000 {
            let p = i as f32 / 1000.0;
            let BuildStage::Under(s) = body_stage(p, false, true) else {
                panic!("недострой обязан быть Under");
            };
            assert!(s <= 1, "прогресс {p} дал стадию стены {s}");
        }
    }

    /// Леса: у стены и у ворот их нет (`ontagstates.inc:253` — нужен авточайлд
    /// и `not bgate`), у обычного здания есть.
    #[test]
    fn scaffold_only_on_regular_buildings() {
        assert!(has_child(false, false), "обычное здание — леса есть");
        assert!(!has_child(true, false), "стена: авточайлда нет вовсе");
        assert!(!has_child(true, true), "ворота: ветка отключена по bgate");
        assert!(
            !has_child(false, true),
            "ворота — не стена, но всё равно без"
        );
    }

    /// Стадия монотонна по прогрессу: храповик ядра
    /// (`Building::build_progress`) не должен уметь «разобрать» здание назад.
    #[test]
    fn stage_is_monotone_in_progress() {
        let mut prev = 0;
        for i in 0..=1000 {
            let s = under_stage(i as f32 / 1000.0);
            assert!(s >= prev, "стадия упала на {i}: {prev} → {s}");
            prev = s;
        }
        assert_eq!(prev, 3);
    }

    /// §8 п. 5 и `settagstates.inc:32-52` теперь считает ЯДРО: готовое здание
    /// лежит `_death1` 30 с, потом `_death2` ещё 30 с; недострой минует
    /// `_death1`; шахте сроки удваиваются. Здесь остался только шов «номер
    /// стадии ядра → суффикс меша», по которому клиент рисует обломки.
    #[test]
    fn ruin_stage_numbers_come_from_the_core() {
        assert_eq!(
            body_mesh_name("ausbar", BuildStage::Ruin(sim::ruins::STAGE_RUBBLE_0)),
            "ausbar_death1.mesh"
        );
        assert_eq!(
            body_mesh_name("ausbar", BuildStage::Ruin(sim::ruins::STAGE_RUBBLE_1)),
            "ausbar_death2.mesh"
        );
        // Сроки — тиками, а не секундами клиента: 30 с при 20 тиках/с.
        assert_eq!(sim::ruins::STAGE_0_TICKS, 30 * sim::TICK_RATE);
        assert_eq!(sim::ruins::STAGE_1_TICKS, 30 * sim::TICK_RATE);
    }

    /// Имена вариантов руин — `<actor>_death1/2` и `<actor>_death1a/2a`,
    /// материал ребёнка — обломки.
    #[test]
    fn ruin_mesh_names_and_material() {
        let d1 = BuildStage::Ruin(0);
        let d2 = BuildStage::Ruin(1);
        assert_eq!(body_mesh_name("ausbar", d1), "ausbar_death1.mesh");
        assert_eq!(body_mesh_name("ausbar", d2), "ausbar_death2.mesh");
        assert_eq!(child_mesh_name("ausbar", d1), "ausbar_death1a.mesh");
        assert_eq!(child_material(d1), "debris");
        assert_eq!(child_material(d2), "debris");
    }
}
