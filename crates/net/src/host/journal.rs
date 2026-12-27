use super::{Arc, Command, Replay, CHECKPOINT_PERIOD};

const PAGE_TICKS: usize = CHECKPOINT_PERIOD as usize;
type Batch = Arc<Vec<Command>>;
type Page = Arc<Vec<Batch>>;

/// Полные страницы разделяются с писателем. После догоняющего advance
/// последняя страница может быть неполной. При её дописывании копируются
/// только ссылки на батчи, включая батчи с большими выделениями юнитов.
#[derive(Clone, Default)]
pub(super) struct Journal {
    pages: Vec<Page>,
    len: usize,
}

impl Journal {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn push(&mut self, batch: Vec<Command>) {
        if self.len.is_multiple_of(PAGE_TICKS) {
            self.pages.push(Arc::new(Vec::with_capacity(PAGE_TICKS)));
        }
        let page = Arc::make_mut(self.pages.last_mut().unwrap());
        page.push(Arc::new(batch));
        self.len += 1;
    }

    pub(super) fn batch(&self, tick: usize) -> &Vec<Command> {
        &self.pages[tick / PAGE_TICKS][tick % PAGE_TICKS]
    }

    pub(super) fn replay(&self, start: &Replay, ticks: u64, hash: u64) -> Replay {
        debug_assert!(ticks <= self.len as u64);
        let mut replay = start.clone();
        replay.ticks = ticks;
        replay.expected_hash = hash;
        replay.commands = self
            .pages
            .iter()
            .flat_map(|page| page.iter())
            .take(ticks as usize)
            .enumerate()
            .flat_map(|(tick, batch)| batch.iter().map(move |cmd| (tick as u64, cmd.clone())))
            .collect();
        replay
    }
}

/// Независимый от мира префикс для фоновой записи. Копирование команд
/// и исходных данных начинается только при сборке повтора.
pub struct ReplayCheckpoint {
    pub(super) start: Arc<Replay>,
    pub(super) journal: Journal,
    pub(super) tick: u64,
    pub(super) hash: u64,
}

impl ReplayCheckpoint {
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn into_replay(self) -> Replay {
        self.journal.replay(&self.start, self.tick, self.hash)
    }
}
