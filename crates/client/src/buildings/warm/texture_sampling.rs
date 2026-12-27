use super::*;
use bevy::image::{ImageAddressMode, ImageFilterMode};

fn assert_repeat(image: &Image) {
    let ImageSampler::Descriptor(d) = &image.sampler else {
        panic!("Для корпуса нужен собственный сэмплер");
    };
    assert_eq!(d.address_mode_u, ImageAddressMode::Repeat);
    assert_eq!(d.address_mode_v, ImageAddressMode::Repeat);
    assert_eq!(d.mag_filter, ImageFilterMode::Linear);
    assert_eq!(d.min_filter, ImageFilterMode::Linear);
    assert_eq!(d.mipmap_filter, ImageFilterMode::Linear);
}

#[test]
fn model_and_decal_can_share_a_path_but_not_a_sampler() {
    let Ok(dir) = importer::find_game_dir(None) else {
        return;
    };
    let path = importer::text::find_material_texture(&dir, "spacen").unwrap();
    for decal_first in [false, true] {
        let mut pool = ImagePool::new(&dir, false);
        let body = TextureKey::Model(path.clone());
        let decal = TextureKey::Decal(path.clone());
        let keys = if decal_first {
            [&decal, &body]
        } else {
            [&body, &decal]
        };
        for key in keys {
            pool.decode_resolved(key.clone(), "spacen").unwrap();
        }
        let mut images = Assets::default();
        let handles = pool.install(&mut images);
        let model = images.get(&handles.get(Some(&body)).unwrap()).unwrap();
        let ground = images.get(&handles.get(Some(&decal)).unwrap()).unwrap();
        assert_repeat(model);
        assert!(matches!(ground.sampler, ImageSampler::Default));
        assert!(model.data == ground.data);
    }
}

#[test]
fn spacen_warm_and_direct_keep_uv_and_both_seasonal_dds() {
    let Ok(dir) = importer::find_game_dir(None) else {
        return;
    };
    for (winter, name) in [(false, "spacen"), (true, "spacenw")] {
        let path = importer::text::find_material_texture(&dir, name).unwrap();
        let dds = std::fs::read(&path).unwrap();
        let mut meshes = Assets::default();
        let mut images = Assets::default();
        let mut res = BuildingRes::default();
        let job = Job {
            class: 0,
            light: true,
            stages: true,
        };
        let warm = warm_class(job, "spacen".into(), dir.clone(), true, winter);
        let key = warm.body.as_ref().unwrap().texture.as_ref().unwrap();
        assert_eq!(key, &TextureKey::Model(path));
        println!("{key:?} {} байт DDS без заголовка", dds.len() - 128);
        install_warmed(
            *warm,
            &mut res,
            &mut meshes,
            &mut images,
            &mut Assets::default(),
        );
        let direct = build_now_model(&dir, "spacen", 0, winter, &mut meshes, &mut images).unwrap();
        for body in [res.models[&(0, 0)].as_ref().unwrap(), &direct] {
            let image = images.get(body.texture.as_ref().unwrap()).unwrap();
            assert_repeat(image);
            assert_eq!(image.texture_descriptor.mip_level_count, 12);
            assert_eq!(
                image.texture_descriptor.format,
                bevy::render::render_resource::TextureFormat::Bc3RgbaUnormSrgb
            );
            assert_eq!((image.width(), image.height()), (2048, 2048));
            assert!(image.data.as_deref() == Some(&dds[128..]), "{name}");
            let mesh = meshes.get(&body.mesh).unwrap();
            let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) =
                mesh.attribute(Mesh::ATTRIBUTE_UV_0)
            else {
                panic!("UV0")
            };
            assert_eq!(uv.len(), 22_805);
            let Some(Indices::U32(indices)) = mesh.indices() else {
                panic!("индексы")
            };
            assert_eq!(indices.len(), 43_074);
            let center = |triangle: usize| {
                indices[triangle * 3..][..3]
                    .iter()
                    .map(|&i| Vec2::from_array(uv[i as usize]))
                    .sum::<Vec2>()
                    / 3.0
            };
            let left = center(224);
            let right = center(2902);
            assert!((right - left - Vec2::X).length() < 1e-5);
            assert!((center(13780).y - 1.063921).abs() < 1e-5);
        }
        for stage in [
            importer::BuildStage::Under(0),
            importer::BuildStage::Ruin(0),
        ] {
            let part = build_now_stage(
                &dir,
                "spacen",
                0,
                stage,
                true,
                winter,
                &mut meshes,
                &mut images,
            )
            .unwrap();
            let image = images.get(part.body.texture.as_ref().unwrap()).unwrap();
            assert_repeat(image);
            assert!(
                image.data.as_deref() == Some(&dds[128..]),
                "{stage:?} {name}"
            );
            assert_repeat(
                images
                    .get(part.child.unwrap().texture.as_ref().unwrap())
                    .unwrap(),
            );
        }
    }
}
