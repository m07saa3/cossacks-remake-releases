//! Постоянные коэффициенты вклада четырёх слоёв грунта.
use super::*;
use importer::terrain::{ALPHA_COLS, ALPHA_ROWS, ALPHA_TILE};

// 14 одиночных кодов, 36 упорядоченных пар и 24 тройки на вариант:
// углы слоёв попарно непересекающиеся, хотя бы один угол принадлежит основанию.
const SIDE: u32 = 16;
const SIZE: u32 = SIDE * ALPHA_TILE;

pub(super) struct Masks<'a> {
    pub(super) blocks: Vec<String>,
    source: &'a [u8],
    slots: BTreeMap<[u8; 3], u32>,
    pixels: Vec<u8>,
}

impl<'a> Masks<'a> {
    pub(super) fn new(image: &'a Image) -> Option<Self> {
        if image.width() != ALPHA_COLS * ALPHA_TILE || image.height() != ALPHA_ROWS * ALPHA_TILE {
            return None;
        }
        Some(Self {
            blocks: Vec::new(),
            source: image.data.as_deref()?,
            slots: BTreeMap::new(),
            pixels: Vec::new(),
        })
    }

    /// Один адрес масок на клетку, включая диагональные стыки и оба варианта.
    pub(super) fn uv(
        &mut self,
        corners: [usize; 4],
        layers: &[usize],
        variant: u8,
    ) -> ([f32; 2], [f32; 2]) {
        let mut codes = [0; 3];
        for (code, &layer) in codes.iter_mut().zip(layers) {
            *code = mask_code(corners, layer) | (variant << 4);
        }
        let slot = self.slots.get(&codes).copied().unwrap_or_else(|| {
            let slot = self.slots.len() as u32;
            debug_assert!(slot < SIDE * SIDE);
            self.pixels
                .resize(((slot / SIDE + 1) * SIZE * ALPHA_TILE * 8) as usize, 0);
            let sources = codes.map(|code| {
                let (cx, cy) = importer::terrain::mask_cell(code & 15, code >> 4);
                ((cy * ALPHA_COLS * ALPHA_TILE + cx) * ALPHA_TILE) as usize
            });
            for y in 0..ALPHA_TILE {
                for x in 0..ALPHA_TILE {
                    let offset = (y * ALPHA_COLS * ALPHA_TILE + x) as usize;
                    let mut weights = [0.; 4];
                    let mut remaining = 1.;
                    // Слой перекрыт всеми последующими. Включаем их
                    // прозрачность в вес один раз при подготовке участка.
                    for i in (0..layers.len()).rev() {
                        let alpha = self.source[(sources[i] + offset) * 4 + 3] as f32 / 255.;
                        weights[i + 1] = remaining * alpha;
                        remaining *= 1. - alpha;
                    }
                    weights[0] = remaining;
                    let dst = ((slot / SIDE * ALPHA_TILE + y) * SIZE + slot % SIDE * ALPHA_TILE + x)
                        as usize
                        * 8;
                    for (channel, value) in
                        self.pixels[dst..dst + 8].chunks_exact_mut(2).zip(weights)
                    {
                        channel.copy_from_slice(&half::f16::from_f32(value).to_le_bytes());
                    }
                }
            }
            self.slots.insert(codes, slot);
            slot
        });
        let x = (slot % SIDE) as f32;
        let y = (slot / SIDE) as f32;
        let side = SIDE as f32;
        ([(x + 1.) / side, (y + 1.) / side], [x / side, y / side])
    }

    pub(super) fn finish(mut self) -> Option<Image> {
        if self.pixels.is_empty() {
            return None;
        }
        self.pixels.resize((SIZE * SIZE * 8) as usize, 0);
        let mut image = Image::new(
            bevy::render::render_resource::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            self.pixels,
            bevy::render::render_resource::TextureFormat::Rgba16Float,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::Descriptor(ground_mask_sampler());
        Some(image)
    }
}

/// У DDS каждого блока уже есть цепочка mip в порядке слоя массива.
/// Сохраняем исходный формат и байты. При несовпадении набор остаётся раздельным.
pub(super) fn texture_array(
    count: usize,
    mut images: impl Iterator<Item = Option<Image>>,
) -> Option<Image> {
    use bevy::render::render_resource::{TextureDimension, TextureViewDimension};
    let mut array = images.next()??;
    let desc = &array.texture_descriptor;
    let size = array.data.as_ref()?.len();
    if count > 256 || desc.dimension != TextureDimension::D2 || desc.size.depth_or_array_layers != 1
    {
        return None;
    }
    let data = array.data.as_mut()?;
    data.reserve_exact((count - 1) * size);
    for _ in 1..count {
        let mut image = images.next()??;
        let d = &image.texture_descriptor;
        if d.dimension != desc.dimension
            || d.size != desc.size
            || d.format != desc.format
            || d.mip_level_count != desc.mip_level_count
            || image.data_order != array.data_order
            || image.sampler != array.sampler
            || image.data.as_ref()?.len() != size
        {
            return None;
        }
        data.append(image.data.as_mut()?);
    }
    array.texture_descriptor.size.depth_or_array_layers = count as u32;
    array.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    Some(array)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atlas() -> Image {
        let pixels = (0..ALPHA_COLS * ALPHA_ROWS * ALPHA_TILE * ALPHA_TILE)
            .flat_map(|i| [255, 255, 255, (i ^ (i >> 8)) as u8])
            .collect();
        Image::new(
            bevy::render::render_resource::Extent3d {
                width: ALPHA_COLS * ALPHA_TILE,
                height: ALPHA_ROWS * ALPHA_TILE,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            pixels,
            bevy::render::render_resource::TextureFormat::Rgba8Unorm,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        )
    }

    #[test]
    fn all_mask_combinations_keep_the_original_texels_and_layer_order() {
        let atlas = atlas();
        let mut masks = Masks::new(&atlas).unwrap();
        let mut max_error = 0.0_f32;
        for variant in 0..=1 {
            for value in 0..256 {
                let corners = std::array::from_fn(|i| (value >> (2 * i)) & 3);
                let (layers, count) = cell_layers(corners, &[0, 1, 2, 3]);
                if count == 1 {
                    continue;
                }
                let top = &layers[1..count];
                let (_, lo) = masks.uv(corners, top, variant);
                let x0 = (lo[0] * SIZE as f32) as usize;
                let y0 = (lo[1] * SIZE as f32) as usize;
                let mut alphas = [0.; 3];
                for y in 0..ALPHA_TILE as usize {
                    for x in 0..ALPHA_TILE as usize {
                        for (channel, &layer) in top.iter().enumerate() {
                            let (_, uv) = mask_uv(corners, layer, variant);
                            let x1 = (uv[0] * atlas.width() as f32) as usize;
                            let y1 = (uv[1] * atlas.height() as f32) as usize;
                            let src = ((y1 + y) * atlas.width() as usize + x1 + x) * 4;
                            alphas[channel] = masks.source[src + 3] as f32 / 255.;
                        }
                        let dst = ((y0 + y) * SIZE as usize + x0 + x) * 8;
                        let weights: [f32; 4] = std::array::from_fn(|i| {
                            half::f16::from_le_bytes(
                                masks.pixels[dst + i * 2..dst + i * 2 + 2]
                                    .try_into()
                                    .unwrap(),
                            )
                            .to_f32()
                        });
                        let expected = [
                            (1. - alphas[0]) * (1. - alphas[1]) * (1. - alphas[2]),
                            alphas[0] * (1. - alphas[1]) * (1. - alphas[2]),
                            alphas[1] * (1. - alphas[2]),
                            alphas[2],
                        ];
                        max_error = max_error.max((weights.iter().sum::<f32>() - 1.).abs());
                        for (a, b) in weights.into_iter().zip(expected) {
                            assert!((a - b).abs() <= 0.00025);
                        }
                    }
                }
            }
        }
        assert_eq!(masks.slots.len(), 148);
        println!("148 mask combinations: max |sum(weights)-1| = {max_error}");
        assert!(max_error <= 0.0005);
    }

    #[test]
    fn incompatible_textures_stay_separate() {
        let mut first = atlas();
        let mut second = atlas();
        second.texture_descriptor.mip_level_count = 2;
        assert!(texture_array(2, [Some(first.clone()), Some(second)].into_iter()).is_none());
        first.data.as_mut().unwrap()[3] = 255;
        let array = texture_array(2, [Some(atlas()), Some(first)].into_iter()).unwrap();
        assert_eq!(array.texture_descriptor.size.depth_or_array_layers, 2);
        let pixels = array.data.unwrap();
        assert_eq!(pixels[3], 0);
        assert_eq!(pixels[pixels.len() / 2 + 3], 255);
    }

    #[test]
    fn the_array_preserves_all_mips_in_layer_order() {
        let image = |value| {
            let mut img = Image::new_uninit(
                bevy::render::render_resource::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
                bevy::render::render_resource::TextureDimension::D2,
                bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            );
            img.texture_descriptor.mip_level_count = 3;
            img.data = Some([vec![value; 64], vec![value + 1; 16], vec![value + 2; 4]].concat());
            img
        };
        let array = texture_array(2, [Some(image(1)), Some(image(5))].into_iter()).unwrap();
        assert_eq!(array.texture_descriptor.mip_level_count, 3);
        assert_eq!(
            array.data.unwrap(),
            [image(1).data.unwrap(), image(5).data.unwrap()].concat()
        );
    }

    #[test]
    fn packed_cells_match_the_reference_mesh_on_partial_chunks_and_edited_borders() {
        use bevy::mesh::VertexAttributeValues::{Float32x2, Float32x3, Uint32};
        let atlas = atlas();
        let mut map = sim::map::Map::open(37, 35);
        let mut layouts = GroundAtlases::default();
        layouts.layouts.insert(
            "grass1".into(),
            TileLayout {
                rows: 2,
                cols: 4,
                tile_size: 128,
            },
        );
        let pits = crate::envnodes::deposit_pits(
            [(sim::economy::RES_GOLD, 0, 10., 10.)].into_iter(),
            &[],
            None,
        );
        assert_eq!(ground_subdiv(&pits, 10., 10.), PIT_SUBDIV);
        let key_of = |p: [f32; 3]| {
            let scale = PIT_SUBDIV as f32;
            ((p[0] * scale) as u32, (p[2] * scale) as u32)
        };
        let mut previous = BTreeMap::new();
        for edit in [false, true] {
            if edit {
                map.set_height(32, 32, sim::Fx::from_num(-4));
            }
            let hf = crate::render::water::HeightField::from_map(&map);
            let original = ground_meshes(&hf, &pits, &[], None, &layouts);
            let mut masks = Masks::new(&atlas).unwrap();
            let packed = build_ground_meshes(&hf, &pits, &[], None, &layouts, Some(&mut masks));
            let mut expected = BTreeMap::<_, Vec<_>>::new();
            for layer in &original {
                let Some(Float32x3(pos)) = layer.mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
                    panic!()
                };
                let Some(Float32x2(uv)) = layer.mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
                    panic!()
                };
                for (p, t) in pos.chunks_exact(4).zip(uv.chunks_exact(4)) {
                    expected
                        .entry(key_of(p[0]))
                        .or_default()
                        .push((layer.block, p, t));
                }
            }
            let mut current = BTreeMap::new();
            for layer in &packed {
                let Some(Float32x3(pos)) = layer.mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
                    panic!()
                };
                let Some(Uint32(ids)) = layer.mesh.attribute(crate::render::GROUND_IDS) else {
                    panic!()
                };
                for (i, p) in pos.chunks_exact(4).enumerate() {
                    let key = key_of(p[0]);
                    let named = expected.remove(&key).unwrap();
                    let scale = GROUND_CHUNK * PIT_SUBDIV;
                    assert_eq!(layer.chunk, (key.0 / scale, key.1 / scale));
                    assert_eq!(layer.count, named.len());
                    for (index, (name, positions, uv)) in named.into_iter().enumerate() {
                        let id = ids[4 * i].to_le_bytes()[index] as usize;
                        assert_eq!(masks.blocks[id], name);
                        assert_eq!(positions, p);
                        let attr = if index == 0 {
                            Mesh::ATTRIBUTE_UV_0
                        } else {
                            crate::render::GROUND_UV[index - 1]
                        };
                        let Some(Float32x2(actual)) = layer.mesh.attribute(attr) else {
                            panic!()
                        };
                        assert_eq!(&actual[4 * i..4 * i + 4], uv);
                    }
                    current.insert(key, p.to_vec());
                }
            }
            assert!(expected.is_empty());
            if edit {
                for key in [(31, 31), (31, 32), (32, 31), (32, 32)] {
                    let key = (key.0 * PIT_SUBDIV, key.1 * PIT_SUBDIV);
                    assert_ne!(previous[&key], current[&key]);
                }
            }
            previous = current;
        }
    }
}
