//! Две раскраски одной остановленной сцены. Наземные текстуры, рамки,
//! подсветка и HUD не кодируют ID, даже если случайно совпал первый цвет.
use super::*;
use bevy::shader::{Shader, Source};

fn replace(app: &mut App, name: &str, source: String) {
    let world = app.world_mut();
    let path = format!("embedded://cossacks_remake/render/{name}.wgsl");
    let shader = world
        .resource::<AssetServer>()
        .get_handle::<Shader>(path)
        .expect("embedded shader");
    let mut assets = world.resource_mut::<Assets<Shader>>();
    let mut data = assets.get_mut(&shader).unwrap();
    data.source = Source::Wgsl(source.into());
}

fn paint(app: &mut App, negative: bool) {
    // Не меняем геометрию, анимацию, материал, clipping, depth, отбрасывание
    // граней или наложение HUD. Код читается только с открытой части силуэта.
    // В обоих проходах чёрный цвет соответствует остальным телам (трупы).
    let code=r#"
    let id = in.color_idx;
    let rgb = vec3<f32>(f32((id % 224u) + 16u), f32((id / 224u) + 16u), 23.0);
    let tag = select(rgb, vec3<f32>(255.0)-rgb, NEGATIVE);
    return vec4<f32>(tint_decode(tag/255.0) * select(0.0,1.0,id>0u && dark<0.001), surface.diffuse.a);
    "#.replace("NEGATIVE",if negative{"true"}else{"false"});
    let src = include_str!("../../../render/vat.wgsl");
    let text = src
        .replace(
            "out.color_idx = u32(inst.w);",
            "out.color_idx = u32(old.w);",
        )
        .replace(
            "return vec4<f32>(tint_decode(lit) * (1.0 - dark), surface.diffuse.a);",
            &code,
        );
    assert!(text.contains("out.color_idx = u32(old.w)") && text.contains("let tag = select(rgb"));
    replace(app, "vat", text);
    for _ in 0..20 {
        app.update();
    }
}

fn counts(a: &[u8], b: &[u8], live: &[bool]) -> Vec<u32> {
    assert_eq!(a.len(), b.len());
    let mut result = vec![0; live.len()];
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if p[2] != 23
            || !(16..240).contains(&p[0])
            || p[1] < 16
            || (0..3).any(|c| p[c] != 255 - q[c])
        {
            continue;
        }
        let id = usize::from(p[0] - 16) + 224 * usize::from(p[1] - 16);
        if id != 0 && live.get(id - 1) == Some(&true) {
            result[id - 1] += 1;
        }
    }
    result
}

pub(super) fn measure(app: &mut App, target: &Handle<Image>, dir: &Path, overview: bool) -> String {
    let game = app.world().resource::<Game>();
    let fow = app.world().resource::<FowRes>();
    let live: Vec<bool> = game
        .interp
        .curr
        .iter()
        .enumerate()
        .map(|(i, u)| {
            game.interp
                .pos(i, game.alpha)
                .is_some_and(|(x, y)| fow.shows(u.owner, x, y))
        })
        .collect();
    assert!(live.len() < 224 * 224);
    // Читаем результат глубины без размытия, виньетки и кривой яркости.
    let tone = include_str!("../../../render/tone.wgsl");
    let (prefix, _) = tone
        .split_once("    var color0 = to_gamma(textureSample(tex0, smp, in.uv).rgb);")
        .unwrap();
    replace(app,"tone",format!("{prefix} return vec4<f32>(to_gamma(textureLoad(tex0, vec2<i32>(in.position.xy),0).rgb),1.0); }}"));
    paint(app, false);
    let a = screenshot(app, target, dir.join("positive.png"));
    paint(app, true);
    let b = screenshot(app, target, dir.join("negative.png"));
    let pixels = counts(&a, &b, &live);
    let at_least = |n| pixels.iter().filter(|&&x| x >= n).count();
    fs::write(
        dir.join("ids.csv"),
        pixels
            .iter()
            .enumerate()
            .map(|(i, p)| format!("{i},{p}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let mut summary = format!(
        " id1={} id4={} id16={} id32={}",
        at_least(1),
        at_least(4),
        at_least(16),
        at_least(32)
    );
    println!("{summary}");
    assert!(at_least(4) > 0, "no valid ID pass");
    if overview {
        assert!(at_least(16) >= 10000);
        // Между камерой и армией ставим непрозрачную стенку поперёк
        // направления взгляда. Подсчёт по координатам при этом не меняется.
        let world = app.world_mut();
        let tf = *world
            .query_filtered::<&Transform, With<Camera3d>>()
            .single(world)
            .unwrap();
        let pos = tf.translation + tf.forward() * 150.;
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(12., 12., 0.5));
        let mat = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                unlit: true,
                ..default()
            });
        world.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            Transform::from_translation(pos).with_rotation(tf.rotation),
        ));
        // Конвейер StandardMaterial может ещё компилироваться. Проверяем
        // готовность по белому центру стенки, до анализа видимости.
        let center = (SIZE.y / 2 * SIZE.x + SIZE.x / 2) as usize * 4;
        assert_ne!(&b[center..center + 3], &[255; 3]);
        let wait = Instant::now();
        let hidden = loop {
            for _ in 0..10 {
                app.update();
            }
            let frame = screenshot(app, target, dir.join("covered.png"));
            if frame[center..center + 3] == [255; 3] {
                break frame;
            }
            assert!(
                wait.elapsed() < Duration::from_secs(5),
                "occluder not ready"
            );
        };
        let after = counts(&a, &hidden, &live);
        let lost = pixels
            .iter()
            .zip(after)
            .filter(|(p, q)| **p >= 16 && *q == 0)
            .count();
        assert!(
            lost > 500 && lost < at_least(16),
            "occlusion control failed: {lost}"
        );
        summary.push_str(&format!(" hidden_by_wall={lost}"));
    }
    summary
}

#[test]
fn count_only_unique_uncovered_live_slots() {
    let a = [
        17, 16, 23, 255, 17, 16, 23, 255, 18, 16, 23, 255, 19, 16, 23, 255,
    ];
    let b = [
        238, 239, 232, 255, 238, 239, 232, 255, 18, 16, 23, 255, 236, 239, 232, 255,
    ];
    assert_eq!(counts(&a, &b, &[true, true, false]), [2, 0, 0]);
}
