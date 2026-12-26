//! Диагностика гладкости запечённой анимации: печатает смещения вершин
//! между соседними кадрами цикла. Гладкие данные — дельты одного порядка;
//! пила/выбросы — шум парсинга или скиннинга.
//!
//! `cargo run -p importer --example framedelta [sid] [cycle]`

fn main() -> anyhow::Result<()> {
    let sid = std::env::args().nth(1).unwrap_or_else(|| "pikeman".into());
    let cycle_name = std::env::args().nth(2).unwrap_or_else(|| "walk".into());
    let game = importer::find_game_dir(None)?;
    let m = importer::load_unit(&game, &sid)?;

    let (start, end) = m
        .cycles
        .iter()
        .find(|c| c.name == cycle_name)
        .map(|c| (c.start as usize, c.end as usize))
        .unwrap_or((0, m.frame_count() - 1));
    println!(
        "{sid}, цикл '{cycle_name}': кадры {start}..={end}, вершин {}",
        m.vertex_count()
    );

    // Габарит модели для масштаба.
    let f0 = &m.frames[start];
    let (mut mn, mut mx) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in f0 {
        for a in 0..3 {
            mn[a] = mn[a].min(p[a]);
            mx[a] = mx[a].max(p[a]);
        }
    }
    println!(
        "bbox кадра {start}: {:.2}x{:.2}x{:.2}",
        mx[0] - mn[0],
        mx[1] - mn[1],
        mx[2] - mn[2]
    );

    let delta = |a: &[[f32; 3]], b: &[[f32; 3]]| -> (f32, f32) {
        let mut max = 0.0f32;
        let mut sum = 0.0f32;
        for (p, q) in a.iter().zip(b) {
            let d = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt();
            max = max.max(d);
            sum += d;
        }
        (max, sum / a.len() as f32)
    };

    println!("кадр -> кадр : max_delta  mean_delta");
    for f in start..end {
        let (max, mean) = delta(&m.frames[f], &m.frames[f + 1]);
        println!("{f:4} -> {:4} : {max:9.4}  {mean:9.4}", f + 1);
    }
    let (max, mean) = delta(&m.frames[end], &m.frames[start]);
    println!("{end:4} -> {start:4} : {max:9.4}  {mean:9.4}  (замыкание цикла)");

    // Траектория одной вершины (первая с заметным движением) по кадрам.
    let probe = (0..m.vertex_count())
        .max_by(|&i, &j| {
            let t = |v: usize| {
                let a = m.frames[start][v];
                let b = m.frames[(start + end) / 2][v];
                ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
            };
            t(i).total_cmp(&t(j))
        })
        .unwrap_or(0);
    println!("траектория вершины {probe}:");
    for f in start..=end {
        let p = m.frames[f][probe];
        println!("  кадр {f:4}: {:8.3} {:8.3} {:8.3}", p[0], p[1], p[2]);
    }
    Ok(())
}
