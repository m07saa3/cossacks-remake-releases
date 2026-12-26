//! Полотно N-C130. Высота над нулём только на суше. Под водой и над ямками
//! залежей оставляем прежний нижний предел, чтобы перекрывать гладь и декали.
use super::Y_FOG;
use crate::{envnodes::DepositPits, render::water::HeightField, scene::ground_subdiv};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

/// Одна сетка на карту, в той же задаче, что и земля. Обычные тайлы делят
/// вершины. Порядок углов и диагональ те же, что у `scene::emit_cell`.
pub(crate) fn relief_mesh(hf: &HeightField, pits: &DepositPits) -> Option<Mesh> {
    if hf.w == 0 || hf.h == 0 || hf.is_flat() {
        return None;
    }
    let (w, h) = (hf.w as f32, hf.h as f32);
    let stride = hf.w + 1;
    let mut positions = Vec::with_capacity((stride * (hf.h + 1)) as usize);
    let mut indices = Vec::with_capacity((6 * hf.w * hf.h) as usize);
    for z in 0..=hf.h {
        for x in 0..=hf.w {
            let y = hf.vertex(x as i32, z as i32).max(0.0);
            positions.push([x as f32, y, z as f32]);
        }
    }
    for z in 0..hf.h {
        for x in 0..hf.w {
            let i = z * stride + x;
            let [a, b, c, d] =
                [i, i + 1, i + stride, i + stride + 1].map(|i| positions[i as usize][1]);
            // В чаше грунт дробится по билинейной высоте, затем только
            // опускается. Над треугольниками 00–11 билинейная поверхность
            // выше максимум на (b+c-a-d)/4. Вне риска не ищем ямки вообще.
            if b + c - a - d >= 4.0 * Y_FOG {
                let n = ground_subdiv(pits, x as f32, z as f32);
                if n > 1 {
                    let start = positions.len() as u32;
                    for row in 0..=n {
                        for col in 0..=n {
                            let u = col as f32 / n as f32;
                            let v = row as f32 / n as f32;
                            let y = a.lerp(b, u).lerp(c.lerp(d, u), v);
                            positions.push([x as f32 + u, y, z as f32 + v]);
                            if row < n && col < n {
                                quad(&mut indices, start + row * (n + 1) + col, n + 1);
                            }
                        }
                    }
                    continue;
                }
            }
            quad(&mut indices, i, stride);
        }
    }
    let uvs: Vec<[f32; 2]> = positions
        .iter_mut()
        .map(|p| {
            let uv = [p[0] / w, p[2] / h];
            p[0] -= w * 0.5;
            p[2] -= h * 0.5;
            uv
        })
        .collect();
    let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
    Some(
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices)),
    )
}

fn quad(indices: &mut Vec<u32>, i: u32, stride: u32) {
    let next = i + stride;
    indices.extend_from_slice(&[i, next, next + 1, i, next + 1, i + 1]);
}
