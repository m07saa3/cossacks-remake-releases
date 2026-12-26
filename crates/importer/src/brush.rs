//! Кисти под объектами (`data/brushes/brushes.mat` + `data/brushes/textures/*.dds`).
//!
//! Под каждым игровым объектом оригинал рисует плоский квадрат с текстурой
//! мягкого кольца — эффект движка `EffectHighlight`. Скрипт называет ему только
//! ИМЯ МАТЕРИАЛА (`gui.script:3390-3470`), а материал лежит в
//! `data/brushes/brushes.mat`: путь текстуры + множитель `FrontProperties.Diffuse`.
//! Итоговый цвет — `tmModulate`, то есть `текстура × диффузка` покомпонентно
//! (спека `docs/spec/selection-rings.md` §3.3).
//!
//! Здесь только ЧТЕНИЕ данных игры: путь к `.dds` и четыре множителя. Сами
//! пиксели декодирует клиент (Bevy умеет DDS сам), в git ничего не кладётся.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::editor::cp1251_to_string;
use crate::hud::parse_sections;
use crate::text::resolve_game_path;

/// Имена материалов, которые реально называет `_gui_UpdateHighlights`
/// (`gui.script:3402, 3438, 3450, 3457, 3461, 3463`). Остальные секции
/// `brushes.mat` (`*.hover`, `selection.ship.*`, `selection.enemy`) мёртвые —
/// спека §3.2, §4.1.
pub const HIGHLIGHT_FRIEND: &str = "highlight.friend";
pub const HIGHLIGHT_ALLY: &str = "highlight.ally";
pub const HIGHLIGHT_ENEMY: &str = "highlight.enemy";
pub const SELECTION_FRIEND: &str = "selection.friend";
/// Четыре класса пятна выделенного ЗДАНИЯ (`gui.script:3438`, порог по
/// `mid = (cw+ch) div 2`).
pub const SELECTION_BUILDING: [&str; 4] = [
    "selection.building.0",
    "selection.building.1",
    "selection.building.2",
    "selection.building.3",
];

/// Один материал кисти: где лежит текстура и на что умножается.
#[derive(Debug, Clone, PartialEq)]
pub struct BrushMaterial {
    /// Абсолютный путь `.dds` в копии игры.
    pub texture: PathBuf,
    /// `FrontProperties.Diffuse` = (R, G, B, A); умножается на тексель.
    pub diffuse: [f32; 4],
}

/// Разбор `brushes.mat` без обращения к диску (пригодно для тестов).
///
/// Формат — плоские секции GSC: `Material.Name`, `Material.Texture.image`,
/// `Material.FrontProperties.Diffuse.{Red,Green,Blue,Alpha}`. Наследование
/// `refkey` не разворачивается и не нужно: все шесть живых материалов задают
/// все четыре компоненты диффузки явно (`brushes.mat:157-239`).
pub fn parse_brushes_mat(text: &str) -> BTreeMap<String, (String, [f32; 4])> {
    let mut out = BTreeMap::new();
    for s in parse_sections(text) {
        let Some(name) = s.get("material.name").filter(|n| !n.is_empty()) else {
            continue;
        };
        let Some(image) = s.get("material.texture.image").filter(|i| !i.is_empty()) else {
            continue;
        };
        let num = |k: &str| -> Option<f32> {
            s.get(&format!("material.frontproperties.diffuse.{k}"))
                .and_then(|v| v.parse::<f32>().ok())
        };
        let (Some(r), Some(g), Some(b), Some(a)) =
            (num("red"), num("green"), num("blue"), num("alpha"))
        else {
            continue;
        };
        out.insert(name.clone(), (image.clone(), [r, g, b, a]));
    }
    out
}

/// Прочитать материалы кистей из копии игры: имя → (путь `.dds`, диффузка).
pub fn load(game_dir: &Path) -> Result<BTreeMap<String, BrushMaterial>> {
    let path = game_dir.join("data").join("brushes").join("brushes.mat");
    let text = cp1251_to_string(
        &std::fs::read(&path).with_context(|| format!("чтение {}", path.display()))?,
    );
    Ok(parse_brushes_mat(&text)
        .into_iter()
        .map(|(name, (image, diffuse))| {
            (
                name,
                BrushMaterial {
                    texture: resolve_game_path(game_dir, &image),
                    diffuse,
                },
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAT: &str = "\
section.begin {refkey=highlight}
   Material.Name = highlight.friend
   Material.Texture.image = .\\data\\brushes\\textures\\highlight.friend.dds
   Material.FrontProperties.Diffuse.Red = 1
   Material.FrontProperties.Diffuse.Green = 1
   Material.FrontProperties.Diffuse.Blue = 1
   Material.FrontProperties.Diffuse.Alpha = 0.3
section.end

section.begin {refkey=selection}
   Material.Name = selection.friend
   Material.Texture.image = .\\data\\brushes\\textures\\selection.friend.dds
   Material.FrontProperties.Diffuse.Red = 1
   Material.FrontProperties.Diffuse.Green = 0.9451
   Material.FrontProperties.Diffuse.Blue = 0.713725
   Material.FrontProperties.Diffuse.Alpha = 0.65
section.end

// целиком закомментированная секция — не в счёт
//section.begin
//   Material.Name = selection.enemy
//section.end
";

    #[test]
    fn parses_texture_and_diffuse() {
        let m = parse_brushes_mat(MAT);
        assert_eq!(m.len(), 2);
        let (img, d) = &m[HIGHLIGHT_FRIEND];
        assert!(img.ends_with("highlight.friend.dds"));
        assert_eq!(*d, [1.0, 1.0, 1.0, 0.3]);
        let (_, d) = &m[SELECTION_FRIEND];
        assert_eq!(*d, [1.0, 0.9451, 0.713_725, 0.65]);
    }

    /// Секция без имени или без картинки пропускается целиком.
    #[test]
    fn skips_incomplete_sections() {
        let m = parse_brushes_mat(
            "section.begin\n   Material.Name = base\n   Material.Texture.image = \nsection.end\n",
        );
        assert!(m.is_empty());
    }
}
