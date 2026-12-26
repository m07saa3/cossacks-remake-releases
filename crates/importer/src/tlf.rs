//! Жёсткое движение актёра поверх однокадрового меша.

use std::{fs, path::Path};

use anyhow::{ensure, Context, Result};

use crate::{actor, object_refs, text};

/// Координаты файла без смены осей. Компоненты кватерниона идут в порядке XYZW.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformFrame {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
}

/// Все кадры списка, включая нулевой. Циклы .aaf индексируют этот список
/// независимо от кадров меша (misc/bui.actor:5–7, aaf/bui.aaf:3).
pub fn load_transforms(game_dir: &Path, race: &str, sid: &str) -> Result<Vec<TransformFrame>> {
    let refs = object_refs(game_dir, race, sid)?;
    ensure!(
        actor::get(&refs.actor_flat, "Reference")
            .is_some_and(|r| r.eq_ignore_ascii_case("aarTransform")),
        "{}: ожидался Reference = aarTransform",
        refs.actor_path.display()
    );
    let rel = actor::get(&refs.actor_flat, "TransformationFrameList.LoadFromFile")
        .with_context(|| format!("{}: нет списка трансформаций", refs.actor_path.display()))?;
    let path = text::resolve_game_path(game_dir, rel);
    read(&path).with_context(|| format!("не удалось загрузить {}", path.display()))
}

pub(crate) fn read(path: &Path) -> Result<Vec<TransformFrame>> {
    parse(&fs::read_to_string(path)?)
}

fn components<const N: usize>((index, line): (usize, &str)) -> Result<[f32; N]> {
    let number = index + 1;
    let mut words = line.split_whitespace();
    let mut values = [0.0_f32; N];
    for v in &mut values {
        *v = words
            .next()
            .and_then(|w| w.parse().ok())
            .filter(|x: &f32| x.is_finite())
            .with_context(|| format!("строка {number}: ожидалось {N} конечных чисел"))?;
    }
    ensure!(words.next().is_none(), "строка {number}: лишние компоненты");
    Ok(values)
}

fn parse(data: &str) -> Result<Vec<TransformFrame>> {
    // actors/misc/bui.tlf:1–562 — строки смещения и поворота чередуются.
    let mut lines = data
        .lines()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty());
    let mut frames = Vec::new();
    while let Some(offset) = lines.next() {
        let translation = components(offset)?;
        let row = lines.next().context("нет кватерниона последнего кадра")?;
        let rotation = components(row)?;
        let norm_sq: f32 = rotation.iter().map(|v| v * v).sum();
        ensure!(
            norm_sq.is_finite() && norm_sq > 0.0,
            "строка {}: вырожденный кватернион",
            row.0 + 1
        );
        frames.push(TransformFrame {
            translation,
            rotation,
        });
    }
    ensure!(!frames.is_empty(), "пустой список трансформаций");
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tlf_preserves_frame_zero_and_component_order() {
        let frames = parse("1 -2 3\r\n0 0 0 1\r\n\r\n4\t5 6\n-0.6 0 0.8 0").unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].translation, [1.0, -2.0, 3.0]);
        assert_eq!(frames[0].rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(frames[1].translation, [4.0, 5.0, 6.0]);
        assert_eq!(frames[1].rotation, [-0.6, 0.0, 0.8, 0.0]);
    }

    #[test]
    fn tlf_rejects_incomplete_or_invalid_frames() {
        for data in [
            "  \n",
            "1 2 3\n0 0 0 1\n4 5 6",
            "1 2\n0 0 0 1",
            "1 2 3 4\n0 0 0 1",
            "1 2 3\n0 0 0",
            "1 2 3\n0 0 0 1 2",
            "1 2 3\n0 0 0 0",
            "1 2 x\n0 0 0 1",
            "NaN 2 3\n0 0 0 1",
            "1 2 3\n0 0 0 inf",
        ] {
            assert!(parse(data).is_err(), "{data:?}");
        }
    }
}
