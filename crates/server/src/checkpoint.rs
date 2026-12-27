//! Один писатель на матч. В работе один префикс, в ожидании только самый
//! свежий. Канал передаёт сигнал, а не историю. Диск и кодек вне блокировки.
use crate::atomic_file::Pending;
use anyhow::{anyhow, Context};
use net::{host::ReplayCheckpoint, HostSession};
use sim::Replay;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

pub(super) struct Writer {
    path: PathBuf,
    pending: Arc<Mutex<Option<ReplayCheckpoint>>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Writer {
    pub(super) fn start(path: PathBuf) -> anyhow::Result<Self> {
        Self::spawn(path, |path, checkpoint| {
            write(path, checkpoint.into_replay())
        })
    }

    fn spawn(
        path: PathBuf,
        mut publish: impl FnMut(&Path, ReplayCheckpoint) -> anyhow::Result<()> + Send + 'static,
    ) -> anyhow::Result<Self> {
        let pending = Arc::new(Mutex::new(None::<ReplayCheckpoint>));
        let (wake, signals) = mpsc::sync_channel(1);
        let queue = pending.clone();
        let target = path.clone();
        let worker = thread::Builder::new()
            .name("replay-checkpoint".into())
            .spawn(move || {
                while signals.recv().is_ok() {
                    let checkpoint = queue.lock().unwrap().take();
                    if let Some(checkpoint) = checkpoint {
                        let tick = checkpoint.tick();
                        match publish(&target, checkpoint) {
                            Ok(()) => println!("[net-host] чекпойнт tick={tick}: реплей обновлён"),
                            Err(err) => println!(
                                "[net-host] чекпойнт tick={tick}: повтор не записан, повторим на следующей границе: {err:#}"
                            ),
                        }
                    }
                }
            })
            .context("запуск писателя повторов")?;
        Ok(Self {
            path,
            pending,
            wake: Some(wake),
            worker: Some(worker),
        })
    }

    pub(super) fn submit(&self, checkpoint: ReplayCheckpoint) {
        let previous = self.pending.lock().unwrap().replace(checkpoint);
        drop(previous);
        // Полный канал уже будит писателя, который заберёт новую точку.
        if let Err(mpsc::TrySendError::Disconnected(_)) = self.wake.as_ref().unwrap().try_send(()) {
            eprintln!("[net-host] писатель повторов остановился");
        }
    }

    fn join(&mut self) -> anyhow::Result<()> {
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow!("сбой писателя повторов"))?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self, host: &HostSession) -> anyhow::Result<()> {
        // Сначала дождаться публикации последней точки. Итог включает
        // хвост до головы и не может быть затёрт запоздалым rename.
        let joined = self.join();
        write(&self.path, host.replay())?;
        joined
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Err(err) = self.join() {
            eprintln!("[net-host] {err:#}");
        }
    }
}

fn write(path: &Path, replay: Replay) -> anyhow::Result<()> {
    let bytes = replay.encode().map_err(|e| anyhow!("кодек реплея: {e}"))?;
    Pending::write(path, &bytes)?.publish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use net::{HostConfig, CHECKPOINT_PERIOD, MS_PER_TICK};
    use std::fs;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(10);

    fn fixture(tag: &str) -> (PathBuf, HostSession) {
        let dir = std::env::temp_dir().join(format!("checkpoint-{tag}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let source = sim::scenario::battle(1, 4 * CHECKPOINT_PERIOD, 401);
        let host = HostSession::new_with_start_map(
            source.world(),
            source.commands,
            HostConfig {
                seed: source.seed,
                ..Default::default()
            },
            source.map,
        );
        (dir.join("match-401.replay"), host)
    }

    fn advance(host: &mut HostSession, head: u64) {
        while host.world().tick < head {
            host.advance(host.world().tick * MS_PER_TICK);
        }
    }

    fn verify(path: &Path, expected: &Replay) {
        let bytes = fs::read(path).unwrap();
        assert_eq!(bytes, expected.encode().unwrap());
        let replay = Replay::decode(&bytes).unwrap();
        assert_eq!(replay.final_hash(), replay.expected_hash);
    }

    #[test]
    fn blocked_checkpoint_keeps_latest_and_cannot_overwrite_final() {
        let (path, mut host) = fixture("blocked");
        let (started, observed) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (published, written) = mpsc::channel();
        let writer = Writer::spawn(path.clone(), move |path, checkpoint| {
            started.send(checkpoint.tick()).unwrap();
            gate.recv_timeout(WAIT).unwrap();
            write(path, checkpoint.into_replay())?;
            published.send(fs::read(path)?).unwrap();
            Ok(())
        })
        .unwrap();
        advance(&mut host, CHECKPOINT_PERIOD);
        writer.submit(host.replay_checkpoint());
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), CHECKPOINT_PERIOD);
        // Запись остановлена до сборки. Хост успевает пройти ещё две
        // границы и хвост. Из двух ожидающих точек нужна только последняя.
        advance(&mut host, 2 * CHECKPOINT_PERIOD);
        writer.submit(host.replay_checkpoint());
        advance(&mut host, 3 * CHECKPOINT_PERIOD);
        let expected = host.replay();
        advance(&mut host, 3 * CHECKPOINT_PERIOD + 5);
        writer.submit(host.replay_checkpoint());
        release.send(()).unwrap();
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), 3 * CHECKPOINT_PERIOD);
        let previous = Replay::decode(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(previous.ticks, CHECKPOINT_PERIOD);
        assert_eq!(previous.final_hash(), previous.expected_hash);
        written.recv_timeout(WAIT).unwrap();
        let final_replay = host.replay();
        let done = thread::spawn(move || writer.finish(&host));
        release.send(()).unwrap();
        done.join().unwrap().unwrap();
        assert!(observed.try_recv().is_err());
        assert_eq!(
            written.recv_timeout(WAIT).unwrap(),
            expected.encode().unwrap()
        );
        verify(&path, &final_replay);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn failed_checkpoint_and_final_preserve_previous_then_retry() {
        let (path, mut host) = fixture("retry");
        advance(&mut host, CHECKPOINT_PERIOD);
        let first = host.replay();
        let writer = Writer::start(path.clone()).unwrap();
        writer.submit(host.replay_checkpoint());
        drop(writer);
        verify(&path, &first);

        let obstacle = path.with_extension("replay.tmp");
        fs::create_dir(&obstacle).unwrap();
        advance(&mut host, 2 * CHECKPOINT_PERIOD);
        let writer = Writer::start(path.clone()).unwrap();
        writer.submit(host.replay_checkpoint());
        assert!(writer.finish(&host).is_err());
        verify(&path, &first);
        fs::remove_dir(&obstacle).unwrap();
        advance(&mut host, 3 * CHECKPOINT_PERIOD);
        let writer = Writer::start(path.clone()).unwrap();
        writer.submit(host.replay_checkpoint());
        drop(writer);
        verify(&path, &host.replay());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
