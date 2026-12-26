use bevy::{prelude::*, render::render_resource::ShaderType};
use std::path::Path;

/// Поля в том же порядке, что в tone.wgsl.
#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub(super) struct Contrast {
    pub(super) average: Vec3,
    pub(super) factor: f32,
    bright: f32,
    saturation: f32,
}

#[derive(Resource, Debug, PartialEq)]
pub(super) struct Presets(pub(super) [Contrast; 2]);

impl Default for Presets {
    fn default() -> Self {
        // Запуск без каталога игры. posteffects.lib:10–15,62–67.
        let base = Contrast {
            average: Vec3::splat(0.5),
            factor: 0.95,
            bright: 1.,
            saturation: 1.,
        };
        Self([
            base,
            Contrast {
                average: Vec3::new(0.5, 0.5, 0.9),
                factor: 0.8,
                ..base
            },
        ])
    }
}

impl Presets {
    pub(super) fn load(game_dir: Option<&Path>) -> Self {
        let Some(root) = game_dir else {
            return Self::default();
        };
        let path = root.join("data/posteffects/posteffects.lib");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_else(|| {
                warn!(
                    "Не прочитаны пресеты {}, использован штатный контраст",
                    path.display()
                );
                Self::default()
            })
    }

    /// dogenerate.inc:2075–2084 и onloadfull.inc:70–79 выбирают Items[0]
    /// или Items[1]. Зимний блок с refkey наследует недостающие поля от [0].
    fn parse(src: &str) -> Option<Self> {
        let mut stack = Vec::new();
        let mut fields = [
            std::collections::BTreeMap::new(),
            std::collections::BTreeMap::new(),
        ];
        let mut inherits = false;
        for line in src.lines().map(str::trim) {
            if line == "struct.end" {
                stack.pop()?;
            } else if let Some((key, tail)) = line
                .split_once(':')
                .filter(|(_, v)| v.trim_start().starts_with("struct.begin"))
            {
                stack.push(key.trim());
                if stack == ["Items", "[1]"] {
                    inherits = tail.contains("{refkey=.Items[0]}");
                }
            } else if let Some((key, value)) = line.split_once('=') {
                let index = match stack.as_slice() {
                    ["Items", "[0]"] => 0,
                    ["Items", "[1]"] => 1,
                    _ => continue,
                };
                fields[index].insert(key.trim(), value.trim());
            }
        }
        if !stack.is_empty() {
            return None;
        }
        let read = |i: usize| {
            let number = |key: &str| {
                fields[i]
                    .get(key)
                    .or_else(|| {
                        if i == 1 && inherits {
                            fields[0].get(key)
                        } else {
                            None
                        }
                    })?
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
            };
            Some(Contrast {
                average: Vec3::new(
                    number("ContrastAvgLumR")?,
                    number("ContrastAvgLumG")?,
                    number("ContrastAvgLumB")?,
                ),
                factor: number("ContrastContrast")?,
                bright: number("ContrastBright")?,
                saturation: number("ContrastSaturate")?,
            })
        };
        Some(Self([read(0)?, read(1)?]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_profiles_use_their_own_fields_and_inherit_only_the_base() {
        let src = "Items : struct.begin
        [0] : struct.begin
           ContrastBright = 1
           ContrastSaturate = 0.87
           ContrastAvgLumR = 0.44
           ContrastAvgLumG = 0.57
           ContrastAvgLumB = 0.52
           ContrastContrast = 0.98
           SSAOColor : struct.begin
              ContrastAvgLumB = 1
           struct.end
        struct.end
        [1] : struct.begin {refkey=.Items[0]}
           ContrastBright = 1.07
           ContrastAvgLumB = 0.77
           ContrastContrast = 0.84
        struct.end
        [2] : struct.begin {refkey=.Items[0]}
           ContrastSaturate = 0
        struct.end
        struct.end";
        let Presets([summer, winter]) = Presets::parse(src).unwrap();
        assert_eq!(
            summer,
            Contrast {
                average: Vec3::new(0.44, 0.57, 0.52),
                factor: 0.98,
                bright: 1.,
                saturation: 0.87
            }
        );
        assert_eq!(
            winter,
            Contrast {
                average: Vec3::new(0.44, 0.57, 0.77),
                factor: 0.84,
                bright: 1.07,
                saturation: 0.87
            }
        );
        assert!(Presets::parse(&src.replace("{refkey=.Items[0]}", "")).is_none());
        assert!(Presets::parse(&src.replace("0.84", "NaN")).is_none());
    }

    #[test]
    fn installed_profiles_match_both_stock_presets() {
        let Ok(root) = importer::find_game_dir(None) else {
            return;
        };
        let src = std::fs::read_to_string(root.join("data/posteffects/posteffects.lib")).unwrap();
        let data = Presets::parse(&src).unwrap();
        assert_eq!(data, Presets::default());
        assert_eq!(data, Presets::load(Some(&root)));
        let winter = data.0[1];
        for (gray, expected) in [
            (0.5, Vec3::new(0.5, 0.5, 0.58)),
            (0.97, Vec3::new(0.876, 0.876, 0.956)),
        ] {
            let result = winter.average.lerp(Vec3::splat(gray), winter.factor);
            assert!(result.abs_diff_eq(expected, 1e-6));
        }
    }
}
