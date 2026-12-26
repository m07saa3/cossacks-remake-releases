use super::*;

#[test]
fn separate_flat_nested_and_disabled_sections() {
    let raw = r#"
default : section.begin
    name = field
    Decal : struct.begin
        material.libmaterialname = old
        SummerLibMaterialName = straw
        WinterLibMaterialName = ice
    struct.end
section.end
//section.begin
//    name = field
//    Decal.SummerLibMaterialName = commented
//section.end
section.begin {refkey=default}
    name = field2
    Decal.material.libmaterialname = mud
    Decal.SummerLibMaterialName = grass
    Decal.WinterLibMaterialName =
section.end
section.begin {refkey=default}
    name = field3
    Decal.material.libmaterialname = sand
    Decal.WinterLibMaterialName = snow
section.end"#;
    let entries: BTreeMap<_, _> = decal_entries(raw).collect();
    assert_eq!(entries.len(), 3);
    for (key, summer, winter) in [
        ("field", "straw", "ice"),
        ("field2", "grass", "mud"),
        ("field3", "sand", "snow"),
    ] {
        let pair = &entries[key];
        assert_eq!(pair.summer, summer);
        assert_eq!(pair.winter, winter);
    }
}

#[test]
fn cache_is_per_installation_and_handles_a_missing_library() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("decals-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mat = "section.begin\nMaterial.Name = yard\nMaterial.Texture.image = plain.dds\nsection.end\n\
               section.begin\nMaterial.Name = frozen\nMaterial.Texture.image = blue.dds\nsection.end";
    for with_lib in [true, false] {
        let dir = root.join(with_lib.to_string());
        let data = dir.join("data/terrain/decals");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("decals.mat"), mat).unwrap();
        if with_lib {
            fs::write(
                data.join("decals.lib"),
                "section.begin\nname = yard\nDecal.WinterLibMaterialName = frozen\nsection.end",
            )
            .unwrap();
        }
        for winter in [false, true, false] {
            let file = if with_lib && winter {
                "blue.dds"
            } else {
                "plain.dds"
            };
            assert_eq!(
                seasonal_decal_texture(&dir, "yard", winter),
                Some(dir.join(file))
            );
        }
        assert!(seasonal_decal_texture(&dir, "absent", true).is_none());
        assert!(Arc::ptr_eq(&library(&dir), &library(&dir)));
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn installed_library_and_seasonal_building_paths() {
    let Ok(dir) = crate::find_game_dir(None) else {
        return;
    };
    let raw = fs::read_to_string(dir.join("data/terrain/decals/decals.lib")).unwrap();
    let sections = text::parse_mat_sections(&raw);
    let winters: Vec<_> = sections
        .iter()
        .filter(|s| s.get("decal.winterlibmaterialname").is_some())
        .collect();
    let winter_keys: std::collections::BTreeSet<_> =
        winters.iter().map(|s| s.get("name").unwrap()).collect();
    let lib = library(&dir);
    // decals.lib:1–2217. Повторные объявления polartd имеют одинаковые пары.
    assert_eq!((sections.len(), lib.decals.len()), (256, 251));
    assert_eq!((winters.len(), winter_keys.len()), (246, 241));
    for key in ["turba2d", "piepied"] {
        assert!(winter_keys.contains(key));
        for winter in [false, true] {
            assert!(seasonal_decal_texture(&dir, key, winter).is_none());
        }
    }
    // decals.lib:38–41, decals.mat:110–115.
    for (winter, file) in [(false, "envfieldd.dds"), (true, "envfielddw.dds")] {
        let path = seasonal_decal_texture(&dir, "envfieldd", winter).unwrap();
        assert_eq!(path, dir.join("data/terrain/decals/env").join(file));
        assert!(path.is_file());
    }
    // decals.lib:76–79,150–153,679–682,847–850,863–866,887–890,903–906,
    // 927–930,951–954,967–970. Семь alg ссылаются на tur в обоих сезонах.
    for (sid, summer, winter) in [
        ("polbar", "polbard", "polbardw"),
        ("eurgol", "eurgold", "eurgoldw"),
        ("ruscen", "ruscend", "ruscendw"),
        ("algaca", "turacad", "turacadw"),
        ("algart", "turartd", "turartdw"),
        ("algbar", "turbard", "turbardw"),
        ("algbla", "turblad", "turbladw"),
        ("algdip", "turdipd", "turdipdw"),
        ("algsta", "turstad", "turstadw"),
        ("algtem", "turtemd", "turtemdw"),
    ] {
        let original = load_decal(&dir, sid).unwrap();
        assert_eq!(original.name, format!("{sid}d"));
        for (is_winter, material) in [(false, summer), (true, winter)] {
            let d = load_seasonal_decal(&dir, sid, is_winter).unwrap();
            let path = dir
                .join("data/terrain/decals/buildings")
                .join(format!("{material}.dds"));
            assert!(path.is_file(), "{material}");
            assert_eq!(
                d,
                DecalDef {
                    texture: Some(path),
                    ..original.clone()
                }
            );
        }
    }
}
