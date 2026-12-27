use super::*;
use crate::{record_path, run_host, HostArgs, HostStatus};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

mod network;

const WAIT: Duration = Duration::from_secs(15);
const TEST: &str = "background::tests::child";

#[test]
fn child() {
    if std::env::var_os("CR_REPLAY_WRITER_TEST").is_none() {
        return;
    }
    if let Ok(addr) = std::env::var("CR_TEST_REPLAY_GATE") {
        let marker = std::env::var_os("CR_TEST_REPLAY_MARKER").unwrap();
        if fs::File::create_new(marker).is_ok() {
            let mut socket = TcpStream::connect(addr).unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            socket.write_all(&std::process::id().to_le_bytes()).unwrap();
            socket.read_exact(&mut [0]).unwrap();
        }
    }
    let result =
        replay_writer_main(|path, bytes| fs::write(path, bytes).map_err(|err| err.to_string()));
    // Ошибку публикации получит родитель через протокол.
    assert!(!matches!(result, Ok(false)));
}

fn args(tag: &str, ticks: u64) -> HostArgs {
    let record = std::env::temp_dir().join(format!("replay-{tag}-{}", std::process::id()));
    fs::create_dir(&record).unwrap();
    let args = HostArgs {
        record,
        ticks,
        port: 0,
        per_side: 1,
        seed: 77,
        ..Default::default()
    };
    assert_eq!(record_path(&args).parent(), Some(args.record.as_path()));
    args
}

fn play(writer: &ReplayWriter, args: HostArgs) {
    writer
        .run(|| {
            run_host(args, Arc::default(), Arc::default(), |status| {
                assert!(!matches!(status, HostStatus::Guests(true)));
            })
        })
        .unwrap();
}

fn verify(path: &std::path::Path, ticks: u64) {
    let bytes = fs::read(path).unwrap();
    let replay = sim::Replay::decode(&bytes).unwrap();
    assert_eq!(replay.ticks, ticks);
    assert_eq!(replay.final_hash(), replay.expected_hash);
    assert_eq!(bytes, replay.encode().unwrap());
    println!(
        "{} tick={} hash={:016x}",
        path.display(),
        ticks,
        replay.expected_hash
    );
}

#[test]
fn held_process_allows_second_host_same_seed_and_shutdown_drains_both() {
    let mut args = args("blocked", 1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut command = process::command(Some(TEST)).unwrap();
    command
        .env(
            "CR_TEST_REPLAY_GATE",
            listener.local_addr().unwrap().to_string(),
        )
        .env("CR_TEST_REPLAY_MARKER", args.record.join("started"));
    let writer = ReplayWriter::start(command).unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || tx.send(listener.accept().unwrap().0).unwrap());
    play(&writer, args.clone());
    let mut child = rx.recv_timeout(WAIT).unwrap();
    let mut pid = [0; 4];
    child.read_exact(&mut pid).unwrap();
    let pid = u32::from_le_bytes(pid);
    assert_ne!(pid, std::process::id());
    println!("parent={} child={pid}", std::process::id());
    let path = record_path(&args);
    let occupied = args.record.join("match-77-1.replay");
    fs::write(&occupied, b"manual").unwrap();
    args.ticks = 5;
    play(&writer, args.clone());
    assert!(!path.exists());
    assert!(writer.try_result().is_none());
    child.write_all(&[1]).unwrap();
    writer.shutdown().unwrap();
    assert_eq!(fs::read(occupied).unwrap(), b"manual");
    verify(&path, 1);
    verify(&args.record.join("match-77-2.replay"), 5);
    fs::remove_dir_all(args.record).unwrap();
}

#[test]
fn failed_publication_preserves_previous_and_queue_recovers() {
    let mut args = args("error", 1);
    let path = record_path(&args);
    fs::write(&path, b"already here").unwrap();
    let obstacle = path.with_extension("replay.tmp");
    fs::create_dir(&obstacle).unwrap();
    let writer = ReplayWriter::for_test(TEST).unwrap();
    play(&writer, args.clone());
    let error = writer
        .0
        .lock()
        .unwrap()
        .results
        .recv_timeout(WAIT)
        .unwrap()
        .unwrap_err();
    assert!(error.contains("match-77.replay.tmp"), "{error}");
    fs::remove_dir(obstacle).unwrap();
    args.ticks = 2;
    play(&writer, args.clone());
    writer.shutdown().unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"already here");
    verify(&args.record.join("match-77-1.replay"), 2);
    fs::remove_dir_all(args.record).unwrap();
}

#[test]
fn queued_checkpoint_survives_missing_final_writer() {
    let mut args = args("missing-writer", 257);
    let path = record_path(&args);
    // Управляем выдачей заданий вручную, чтобы удержать первое до выхода
    // обоих хостов независимо от расписания потоков.
    let (sender, jobs) = mpsc::channel();
    let writer = ReplayWriter(Arc::new(Mutex::new(Queue {
        sender: Some(sender),
        worker: None,
        results: mpsc::channel().1,
    })));
    let manual = args.record.join("manual.replay");
    let signal = writer
        .save_manual(manual.clone(), Arc::new(vec![]))
        .unwrap();
    let held = jobs.recv_timeout(WAIT).unwrap();

    let (mut host, _, _) = crate::fresh_host(&args);
    let recording = writer.clone().record(path.clone());
    while host.world().tick < net::CHECKPOINT_PERIOD {
        host.advance(host.world().tick * net::MS_PER_TICK);
    }
    let expected = host.replay().encode().unwrap();
    recording.submit(host.replay_checkpoint());
    host.advance(host.world().tick * net::MS_PER_TICK);
    assert_eq!(host.world().tick, 257);
    recording.finish(host).unwrap();
    args.ticks = 1;
    play(&writer, args.clone());
    assert!(!path.exists());
    writer.shutdown().unwrap();

    let mut command = process::command(Some(TEST)).unwrap();
    assert!(held.execute(&mut command).is_none());
    signal.recv_timeout(WAIT).unwrap().unwrap();
    assert!(manual.exists());
    let mut missing = process::executable(&args.record.join("missing.exe"));
    let checkpoint = jobs.recv_timeout(WAIT).unwrap();
    assert!(checkpoint.execute(&mut missing).is_none());
    let final_job = jobs.recv_timeout(WAIT).unwrap();
    let error = final_job.execute(&mut missing).unwrap().unwrap_err();
    assert!(error.contains("запуск процесса записи повтора"), "{error}");
    let next = jobs.recv_timeout(WAIT).unwrap();
    let next_path = next.execute(&mut command).unwrap().unwrap();
    assert_eq!(next_path, args.record.join("match-77-1.replay"));
    verify(&next_path, 1);
    assert!(jobs.try_recv().is_err());
    verify(&path, net::CHECKPOINT_PERIOD);
    assert_eq!(fs::read(path).unwrap(), expected);
    fs::remove_dir_all(args.record).unwrap();
}

#[test]
fn published_checkpoint_is_replaced_only_by_its_own_final() {
    let args = args("checkpoint", 1);
    let path = record_path(&args);
    let writer = ReplayWriter::for_test(TEST).unwrap();
    let (mut host, _, _) = crate::fresh_host(&args);
    let recording = writer.clone().record(path.clone());
    recording.submit(host.replay_checkpoint());
    // Следующее задание подтверждает завершение предыдущей записи.
    let marker = args.record.join("confirmed");
    let signal = writer.save_manual(marker, Arc::new(vec![])).unwrap();
    signal.recv_timeout(WAIT).unwrap().unwrap();
    let initial = fs::read(&path).unwrap();
    assert_eq!(sim::Replay::decode(&initial).unwrap().ticks, 0);
    host.advance(100);
    let ticks = host.world().tick;
    recording.submit(host.replay_checkpoint());
    recording.finish(host).unwrap();
    writer.shutdown().unwrap();
    verify(&path, ticks);
    assert!(!args.record.join("match-77-1.replay").exists());
    fs::remove_dir_all(args.record).unwrap();
}

#[test]
fn shutdown_reports_replaced_checkpoint_without_overwriting_it() {
    let args = args("replaced", 1);
    let path = record_path(&args);
    let writer = ReplayWriter::for_test(TEST).unwrap();
    let (host, _, _) = crate::fresh_host(&args);
    let recording = writer.clone().record(path.clone());
    recording.submit(host.replay_checkpoint());
    let marker = args.record.join("confirmed");
    let signal = writer.save_manual(marker, Arc::new(vec![])).unwrap();
    signal.recv_timeout(WAIT).unwrap().unwrap();
    fs::write(&path, b"other owner").unwrap();
    recording.finish(host).unwrap();
    let error = writer.shutdown().unwrap_err().to_string();
    assert!(error.contains("заменена другим файлом"), "{error}");
    assert_eq!(fs::read(&path).unwrap(), b"other owner");
    assert!(!path.with_extension("replay.tmp").exists());
    fs::remove_dir_all(args.record).unwrap();
}
