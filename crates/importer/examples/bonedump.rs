//! Дамп трансформов костей по кадрам — для охоты на сбойные кадры анимации.
//! `cargo run -p importer --example bonedump [sid] [кадры через запятую]`

use std::path::Path;

fn main() -> anyhow::Result<()> {
    let sid = std::env::args().nth(1).unwrap_or_else(|| "pikeman".into());
    let frames_arg = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "3,4,5,6,7".into());
    let frames: Vec<usize> = frames_arg
        .split(',')
        .filter_map(|s| s.parse().ok())
        .collect();

    let game = importer::find_game_dir(None)?;
    let path = game
        .join("data")
        .join("actors")
        .join("units")
        .join(format!("{sid}.oss"));
    let m = importer::oss::parse(&std::fs::read(Path::new(&path))?)?;
    println!(
        "{}: {} кадров, {} костей, {} вершин",
        path.display(),
        m.num_frames,
        m.num_bones,
        m.bind_positions.len()
    );

    for &f in &frames {
        println!("--- кадр {f}");
        for (b, bt) in m.frames[f].iter().enumerate() {
            let n = (bt.q[0] * bt.q[0] + bt.q[1] * bt.q[1] + bt.q[2] * bt.q[2] + bt.q[3] * bt.q[3])
                .sqrt();
            println!(
                "  кость {b:2}: t=({:7.3},{:7.3},{:7.3})  q=({:7.4},{:7.4},{:7.4},{:7.4}) |q|={n:.4}",
                bt.t[0], bt.t[1], bt.t[2], bt.q[0], bt.q[1], bt.q[2], bt.q[3]
            );
        }
    }
    Ok(())
}
