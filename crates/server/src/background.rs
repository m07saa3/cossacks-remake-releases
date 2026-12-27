//! Клиент владеет очередью на весь срок жизни приложения. Хост отдаёт
//! замороженную сессию, а сборку истории, IPC и ожидание процесса выполняет
//! отдельный поток. Дочерний процесс публикует готовую запись.
mod process;
#[cfg(test)]
mod tests;
pub use process::replay_writer_main;

use anyhow::{anyhow, Context};
use net::{host::ReplayCheckpoint, HostSession};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

type Completion = Result<PathBuf, String>;
type ManualResult = Result<(), String>;

thread_local! {
    static CURRENT: RefCell<Option<ReplayWriter>> = const { RefCell::new(None) };
}

pub(super) fn current() -> Option<ReplayWriter> {
    CURRENT.with(|slot| slot.borrow().clone())
}

#[derive(Clone)]
pub struct ReplayWriter(Arc<Mutex<Queue>>);

struct Queue {
    sender: Option<mpsc::Sender<Job>>,
    worker: Option<JoinHandle<()>>,
    results: mpsc::Receiver<Completion>,
}

enum Job {
    Checkpoint(Arc<Match>),
    Final(Arc<Match>, Box<HostSession>),
    Manual(PathBuf, Arc<Vec<u8>>, mpsc::Sender<ManualResult>),
}

struct Match {
    path: PathBuf,
    pending: Mutex<Option<ReplayCheckpoint>>,
    published: Mutex<Option<process::Published>>,
}

pub(super) struct Recording {
    writer: ReplayWriter,
    session: Arc<Match>,
}

impl ReplayWriter {
    pub fn new() -> anyhow::Result<Self> {
        Self::start(process::command(None)?)
    }

    /// Проверка штатной точки входа собранного клиента из тестового стенда.
    pub fn for_exe(path: &std::path::Path) -> anyhow::Result<Self> {
        Self::start(process::executable(path))
    }

    /// В тестовом бинарнике точка входа — выделенный тест без GUI.
    pub fn for_test(test: &str) -> anyhow::Result<Self> {
        Self::start(process::command(Some(test))?)
    }

    fn start(command: std::process::Command) -> anyhow::Result<Self> {
        let (sender, jobs) = mpsc::channel::<Job>();
        let (done, results) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("replay-writer".into())
            .spawn(move || {
                let mut command = command;
                for job in jobs {
                    if let Some(result) = job.execute(&mut command) {
                        let _ = done.send(result);
                    }
                }
            })
            .context("запуск очереди записи повторов")?;
        Ok(Self(Arc::new(Mutex::new(Queue {
            sender: Some(sender),
            worker: Some(worker),
            results,
        }))))
    }

    /// Включить фоновый режим только для этого вызова хоста. Внешний
    /// net-host и прямые вызовы server::run_host остаются синхронными.
    pub fn run<T>(&self, host: impl FnOnce() -> T) -> T {
        struct Restore(Option<ReplayWriter>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CURRENT.with(|slot| slot.replace(self.0.take()));
            }
        }
        let _restore = Restore(CURRENT.with(|slot| slot.replace(Some(self.clone()))));
        host()
    }

    fn submit(&self, job: Job) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .sender
            .as_ref()
            .and_then(|sender| sender.send(job).ok())
            .ok_or_else(|| "Очередь записи повторов закрыта".to_string())
    }

    pub fn save_manual(
        &self,
        path: PathBuf,
        bytes: Arc<Vec<u8>>,
    ) -> Result<mpsc::Receiver<ManualResult>, String> {
        let (tx, rx) = mpsc::channel();
        self.submit(Job::Manual(path, bytes, tx))?;
        Ok(rx)
    }

    pub fn try_result(&self) -> Option<Completion> {
        self.0.lock().unwrap().results.try_recv().ok()
    }

    /// Вызывать после остановки хоста. Дождаться принятых заданий и
    /// вернуть ошибки, которые UI ещё не успел получить.
    pub fn shutdown(&self) -> anyhow::Result<()> {
        self.0.lock().unwrap().shutdown()
    }

    pub(super) fn record(self, path: PathBuf) -> Recording {
        Recording {
            writer: self,
            session: Arc::new(Match {
                path,
                pending: Mutex::new(None),
                published: Mutex::new(None),
            }),
        }
    }
}

impl Queue {
    fn shutdown(&mut self) -> anyhow::Result<()> {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow!("сбой очереди записи повторов"))?;
        }
        let errors: Vec<_> = self.results.try_iter().filter_map(Result::err).collect();
        anyhow::ensure!(errors.is_empty(), "{}", errors.join("\n"));
        Ok(())
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Err(err) = self.shutdown() {
            eprintln!("[net-host] {err:#}");
        }
    }
}

impl Recording {
    pub(super) fn submit(&self, checkpoint: ReplayCheckpoint) {
        let old = self.session.pending.lock().unwrap().replace(checkpoint);
        if old.is_none() {
            if let Err(err) = self.writer.submit(Job::Checkpoint(self.session.clone())) {
                eprintln!("[net-host] {err}");
            }
        }
    }

    pub(super) fn finish(self, host: HostSession) -> anyhow::Result<()> {
        // FIFO публикует ожидающую точку до итога. Она останется на диске,
        // даже если процесс итоговой записи не запустится.
        self.writer
            .submit(Job::Final(self.session, Box::new(host)))
            .map_err(anyhow::Error::msg)
    }
}

impl Match {
    fn publish(
        &self,
        command: Option<&mut std::process::Command>,
        replay: sim::Replay,
    ) -> Completion {
        // Только поток очереди читает/меняет опубликованный путь. Хост
        // никогда не берёт этот замок и не ждёт дочерний процесс.
        let mut previous = self.published.lock().unwrap();
        let result = match command {
            Some(command) => process::automatic(command, &self.path, previous.as_ref(), &replay),
            None => process::publish(&self.path, previous.as_ref(), &replay),
        }
        .map_err(|err| format!("Не удалось записать {}: {err:#}", self.path.display()))?;
        let path = result.path.clone();
        *previous = Some(result);
        Ok(path)
    }
}

impl Job {
    fn execute(self, command: &mut std::process::Command) -> Option<Completion> {
        match self {
            Self::Checkpoint(session) => {
                let point = session.pending.lock().unwrap().take()?;
                session.publish(None, point.into_replay()).err().map(Err)
            }
            Self::Final(session, host) => Some(session.publish(Some(command), host.replay())),
            Self::Manual(path, bytes, tx) => {
                let result =
                    process::manual(command, &path, &bytes).map_err(|err| format!("{err:#}"));
                // Если форма уже закрыта, ошибка всё равно дойдёт до UI.
                tx.send(result).err().and_then(|lost| lost.0.err()).map(Err)
            }
        }
    }
}
