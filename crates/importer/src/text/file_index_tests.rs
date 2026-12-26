use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Barrier,
};
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("file-index-{}-{id}", std::process::id()));
        match fs::create_dir(&root) {
            Ok(()) => return root,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn missing_root_is_empty_and_first_match_wins() {
    let game = fixture();
    let root = game.join("data/actors");
    assert_eq!(find_file(&game.join("missing"), "test", "actor"), None);
    for (dir, actor) in [("nested.actor", "Test.ACTOR"), ("other", "test.actor")] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join(actor), []).unwrap();
    }
    fs::write(root.join("test.osm"), []).unwrap();
    let mut expected = Vec::new();
    reference_files(&root, "actor", &mut expected);
    assert_eq!(expected.len(), 2);
    assert_eq!(find_file(&root, "TEST", "aCtOr").as_ref(), expected.first());
    assert_eq!(find_file(&root, "test", "OSM"), Some(root.join("test.osm")));
    assert_eq!(find_file(&root, "nested", "actor"), None);
    fs::remove_dir_all(game).unwrap();
}

#[cfg(any(unix, windows))]
#[test]
fn symlinks_follow_directories_and_keep_dangling_files() {
    let game = fixture();
    let root = game.join("actors");
    let other = game.join("other");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(other.join("unit.actor"), []).unwrap();
    #[cfg(unix)]
    use std::os::unix::fs::{symlink as symlink_dir, symlink as symlink_file};
    #[cfg(windows)]
    use std::os::windows::fs::{symlink_dir, symlink_file};
    #[cfg(windows)]
    if let Err(err) = symlink_dir(&other, root.join("link.actor")) {
        // Без прав на создание ссылок доступен только обычный обход.
        fs::remove_dir_all(game).unwrap();
        assert_eq!(err.raw_os_error(), Some(1314));
        eprintln!("symlink: ERROR_PRIVILEGE_NOT_HELD");
        return;
    }
    #[cfg(unix)]
    symlink_dir(&other, root.join("link.actor")).unwrap();
    symlink_file(game.join("absent"), root.join("dangling.actor")).unwrap();
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    reference_files(&root, "actor", &mut expected);
    collect_files(&root, "actor", &mut actual);
    assert_eq!(expected.len(), 2);
    assert_eq!(actual, expected);
    fs::remove_dir_all(game).unwrap();
}

#[test]
fn concurrent_readers_share_one_build() {
    let game = fixture();
    let start = Barrier::new(8);
    let builds = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for ext in ["actor", "ACTOR"].into_iter().cycle().take(8) {
            let game = &game;
            let start = &start;
            let builds = &builds;
            scope.spawn(move || {
                start.wait();
                let slot = index_slot(game, ext);
                let index = slot.get_or_init(|| {
                    builds.fetch_add(1, Ordering::Relaxed);
                    build_index(game, ext)
                });
                assert!(index.is_empty());
            });
        }
    });
    assert_eq!(builds.load(Ordering::Relaxed), 1);
    fs::remove_dir_all(game).unwrap();
}

#[test]
fn building_an_index_does_not_block_another_root() {
    let cold = fixture();
    let hot = fixture();
    let hot_root = hot.join("data/actors");
    fs::create_dir_all(&hot_root).unwrap();
    fs::write(hot_root.join("unit.actor"), []).unwrap();
    assert!(find_file(&hot_root, "unit", "actor").is_some());
    let (started, entered) = mpsc::channel();
    let (finish, resume) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let cold_root = cold.join("data/actors");
        scope.spawn(move || {
            index_slot(&cold_root, "actor").get_or_init(|| {
                started.send(()).unwrap();
                resume.recv().unwrap();
                FileIndex::new()
            });
        });
        entered.recv().unwrap();
        scope.spawn(|| {
            tx.send(find_file(&hot_root, "unit", "actor")).unwrap();
        });
        let response = rx.recv_timeout(Duration::from_secs(5));
        finish.send(()).unwrap();
        assert_eq!(response.unwrap(), Some(hot_root.join("unit.actor")));
    });
    fs::remove_dir_all(cold).unwrap();
    fs::remove_dir_all(hot).unwrap();
}

// Прежний обход, включая отдельный запрос метаданных на каждую запись.
fn reference_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            reference_files(&path, ext, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            out.push(path);
        }
    }
}

/// Запускать по одному разу в новом процессе release, чтобы сбросить FILE_INDEX.
#[test]
#[ignore = "требует установленной игры, измеряет холодный и повторный поиск"]
fn actor_index_profile() {
    let root = crate::find_game_dir(None).unwrap().join("data/actors");
    let start = Instant::now();
    std::hint::black_box(find_file(&root, "ausaca", "actor"));
    let cold = start.elapsed();
    let start = Instant::now();
    for _ in 0..100_000 {
        std::hint::black_box(find_file(&root, "ausaca", "actor"));
    }
    let hot = start.elapsed();

    let mut expected = Vec::new();
    reference_files(&root, "ACTOR", &mut expected);
    assert!(!expected.is_empty());
    let mut actual = Vec::new();
    collect_files(&root, "aCtOr", &mut actual);
    assert_eq!(actual, expected);
    let mut first = FileIndex::new();
    for path in &expected {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        first
            .entry(stem.to_ascii_lowercase())
            .or_insert_with(|| path.clone());
    }
    assert!(first.contains_key("ausaca"));
    for (stem, path) in &first {
        assert_eq!(find_file(&root, stem, "Actor").as_ref(), Some(path));
    }
    println!(
        "N-P26 files={} stems={} cold_us={} hot_100k_us={}",
        actual.len(),
        first.len(),
        cold.as_micros(),
        hot.as_micros()
    );
}
