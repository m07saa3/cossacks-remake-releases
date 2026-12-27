//! LAN recovery archive (docs/spec/lan-migration.md §3.1–3.2).
//! A complete prefix and received batches are independent from the playback
//! queue and the user's replay download.
use crate::{HostSession, SIDE_OBSERVER};
use serde::{Deserialize, Serialize};
use sim::{Command, Replay};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const MIGRATION_ID: u64 = 1 << 63;
const RETRY_MS: u64 = 2000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MigrationPrefix {
    pub replay: Replay,
    pub slots: Vec<u8>,
    pub scripted: Vec<(u64, Command)>,
    pub tick_rate: u32,
    pub ticks: u64,
    pub allow_spawn: bool,
}

/// Verified host, prepared in the old ClientSession's owning thread.
pub struct MigrationRecovery {
    pub(crate) secure: Option<crate::UdpServerTransport>,
    pub(crate) host: HostSession,
    pub(crate) side: u8,
    pub(crate) name: String,
    pub(crate) seed: u64,
    pub(crate) tick_rate: u32,
    pub(crate) ticks: u64,
}

impl MigrationRecovery {
    pub fn secure_address(&self) -> Option<std::net::SocketAddr> {
        self.secure
            .as_ref()
            .map(|socket| (std::net::Ipv4Addr::LOCALHOST, socket.local_addr().port()).into())
    }

    pub fn take_transport(&mut self) -> Option<crate::UdpServerTransport> {
        self.secure.take()
    }
    pub fn side(&self) -> u8 {
        self.side
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn tick(&self) -> u64 {
        self.host.world().tick
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn tick_rate(&self) -> u32 {
        self.tick_rate
    }

    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    pub fn into_host(self) -> HostSession {
        self.host
    }
}

#[derive(Default)]
pub(crate) struct Archive {
    pub internet_sides: Option<Vec<u8>>,
    pub offered: bool,
    pub side: Option<u8>,
    pub roster: BTreeMap<u8, String>,
    pub colors: Vec<u8>,
    prefix: Option<Arc<MigrationPrefix>>,
    tail: BTreeMap<u64, Vec<Command>>,
    // First missing tick after the authoritative prefix (spec §3.1.5).
    // Monotonic within one archive; zero until a prefix has been accepted.
    head: u64,
    #[cfg(test)]
    advanced_batches: u64,
    required_head: u64,
    pub snapshot: Option<(u64, u64)>,
    prior_prefix_hashes: BTreeMap<u64, u64>,
    pub download: crate::replay_transfer::Download,
    retry_at: u64,
    conflict: bool,
    error: Option<String>,
}

impl Archive {
    pub fn reset_transfer(&mut self) {
        *self = Self {
            side: self.side,
            roster: std::mem::take(&mut self.roster),
            colors: std::mem::take(&mut self.colors),
            ..Self::default()
        };
    }
    pub fn at_boundary(&self, tick: u64) -> bool {
        self.head == tick && self.ready().is_ok()
    }
    pub fn batch(&mut self, tick: u64, cmds: &[Command]) {
        if !self.offered {
            return;
        }
        self.required_head = self.required_head.max(tick.saturating_add(1));
        if let Some(prefix) = &self.prefix {
            if tick < prefix.replay.ticks {
                self.conflict |= !matches_batch(&prefix.replay, tick, cmds);
                return;
            }
        }
        if let Some(old) = self.tail.get(&tick) {
            self.conflict |= old != cmds;
        } else {
            self.tail.insert(tick, cmds.to_vec());
            if self.prefix.is_some() && tick == self.head {
                self.advance_head();
            }
        }
    }

    pub fn snapshot(&mut self, tick: u64, hash: u64) {
        self.required_head = self.required_head.max(tick);
        self.snapshot = Some((tick, hash));
    }

    pub fn disconnect(&mut self) {
        self.download.abort("Соединение прервано");
    }

    pub fn poll(&mut self, now: u64, tick_rate: u32, connected: bool) -> Option<crate::ClientMsg> {
        self.download.poll(now);
        if let Some(result) = self.download.result.take() {
            self.error = result
                .and_then(|bytes| self.accept(&bytes, tick_rate))
                .err();
            self.retry_at = now.saturating_add(RETRY_MS);
        }
        if connected
            && self.offered
            && !self.conflict
            && now >= self.retry_at
            && (self.prefix.is_none() || self.head < self.required_head)
        {
            if let Ok(request) = self.download.start_migration() {
                self.retry_at = now.saturating_add(RETRY_MS);
                return Some(request);
            }
        }
        None
    }

    fn accept(&mut self, bytes: &[u8], tick_rate: u32) -> Result<(), String> {
        let (prefix, used): (MigrationPrefix, usize) = bincode::serde::decode_from_slice(
            bytes,
            bincode::config::standard().with_limit::<{ 64 * 1024 * 1024 }>(),
        )
        .map_err(|err| err.to_string())?;
        if used != bytes.len()
            || prefix.replay.version != sim::replay::REPLAY_VERSION
            || !prefix.replay.commands.is_sorted_by_key(|c| c.0)
            || prefix
                .replay
                .commands
                .last()
                .is_some_and(|c| c.0 >= prefix.replay.ticks)
            || !prefix.scripted.is_sorted_by_key(|c| c.0)
            || prefix
                .scripted
                .first()
                .is_some_and(|c| c.0 < prefix.replay.ticks)
            || self
                .internet_sides
                .as_ref()
                .map_or(prefix.slots.len() != 2, |sides| {
                    prefix.slots.len() != sides.len()
                        || !sides.iter().all(|s| prefix.slots.contains(s))
                })
            || prefix
                .slots
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != prefix.slots.len()
            || prefix.slots.iter().any(|&s| s as usize >= sim::MAX_PLAYERS)
            || !self.side.is_some_and(|s| prefix.slots.contains(&s))
            || prefix.tick_rate != tick_rate
            || !matches!(prefix.tick_rate, 14 | 20 | 28)
            || (prefix.ticks != 0 && prefix.replay.ticks > prefix.ticks)
        {
            return Err("Некорректная история переноса".into());
        }
        let h = prefix.replay.ticks;
        if let Some(old) = &self.prefix {
            if h < old.replay.ticks {
                return Err("Устаревшая история переноса".into());
            }
            if old.slots != prefix.slots
                || old.tick_rate != prefix.tick_rate
                || old.ticks != prefix.ticks
                || old.allow_spawn != prefix.allow_spawn
                || old.replay.seed != prefix.replay.seed
                || !old.replay.commands.iter().eq(prefix
                    .replay
                    .commands
                    .iter()
                    .take_while(|c| c.0 < old.replay.ticks))
                || (h == old.replay.ticks
                    && old.replay.expected_hash != prefix.replay.expected_hash)
            {
                self.conflict = true;
            }
        }
        self.conflict |= self
            .tail
            .range(..h)
            .any(|(&tick, cmds)| !matches_batch(&prefix.replay, tick, cmds));
        if self.conflict {
            return Err("История переноса противоречит полученным командам".into());
        }
        if let Some(old) = &self.prefix {
            self.prior_prefix_hashes
                .insert(old.replay.ticks, old.replay.expected_hash);
        }
        self.tail = self.tail.split_off(&h);
        self.prefix = Some(Arc::new(prefix));
        // A new prefix can close a gap, or overlap an already scanned tail.
        // Keep the frontier across overlaps to avoid rescanning that tail.
        self.head = self.head.max(h);
        self.advance_head();
        Ok(())
    }

    fn advance_head(&mut self) {
        for (&tick, _) in self.tail.range(self.head..) {
            if tick != self.head || self.head == u64::MAX {
                break;
            }
            self.head += 1;
            #[cfg(test)]
            {
                self.advanced_batches += 1;
            }
        }
    }

    pub fn ready(&self) -> Result<(), &str> {
        if self.internet_sides.is_some() && self.head < self.required_head {
            return Err("Неполная история переноса");
        }
        if !self.offered {
            return Err("Перенос недоступен в этой партии");
        }
        if self.conflict {
            return Err("История переноса противоречит полученным командам");
        }
        let prefix = self.prefix.as_ref().ok_or(
            self.error
                .as_deref()
                .unwrap_or("История с начала партии ещё не получена"),
        )?;
        if self
            .side
            .is_none_or(|s| s == SIDE_OBSERVER || !prefix.slots.contains(&s))
            || prefix.slots.iter().any(|s| !self.roster.contains_key(s))
        {
            return Err("Не получен полный состав игроков");
        }
        if prefix.ticks != 0 && self.head >= prefix.ticks {
            return Err("Матч завершён");
        }
        Ok(())
    }

    pub fn head(&self) -> u64 {
        self.head
    }

    pub fn finish_preparation(
        &self,
        mut recovery: MigrationRecovery,
        current: Option<(u64, u64)>,
        finalizing: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<MigrationRecovery, String> {
        self.ready().map_err(str::to_owned)?;
        let from = recovery.tick();
        if self.head < from {
            return Err("История переноса устарела".into());
        }
        let mut checks = self.prior_prefix_hashes.clone();
        if let Some((tick, hash)) = self.snapshot {
            if checks.insert(tick, hash).is_some_and(|old| old != hash) {
                return Err("История переноса не совпала со снимком".into());
            }
        }
        if let Some((tick, hash)) = current {
            if checks.insert(tick, hash).is_some_and(|old| old != hash) {
                return Err("История переноса не совпала с текущим миром".into());
            }
        }
        let tail = self
            .tail
            .range(from..self.head)
            .map(|(_, cmds)| cmds.clone())
            .collect::<Vec<_>>();
        if tail.len() as u64 != self.head - from {
            return Err("Префикс изменился во время подготовки".into());
        }
        recovery
            .host
            .extend_migration(tail, &checks, finalizing, cancelled)?;
        Ok(recovery)
    }

    pub fn prepare(&self, current: Option<&sim::World>) -> Result<MigrationRecovery, String> {
        self.prepare_inner(
            current.map(|w| (w.tick, sim::snapshot::state_hash(w))),
            || false,
        )
    }

    pub fn preparation(&self, from: u64) -> Self {
        Self {
            internet_sides: self.internet_sides.clone(),
            offered: self.offered,
            side: self.side,
            roster: self.roster.clone(),
            colors: self.colors.clone(),
            prefix: self.prefix.clone(),
            tail: self
                .tail
                .range(from..)
                .map(|(&tick, cmds)| (tick, cmds.clone()))
                .collect(),
            head: self.head,
            required_head: self.required_head,
            snapshot: self.snapshot,
            prior_prefix_hashes: self.prior_prefix_hashes.clone(),
            conflict: self.conflict,
            ..Self::default()
        }
    }

    pub fn prepare_inner(
        &self,
        current: Option<(u64, u64)>,
        cancelled: impl Fn() -> bool,
    ) -> Result<MigrationRecovery, String> {
        self.ready().map_err(str::to_owned)?;
        let prefix = self.prefix.as_ref().unwrap().as_ref().clone();
        let seed = prefix.replay.seed;
        let tick_rate = prefix.tick_rate;
        let ticks = prefix.ticks;
        let side = self.side.unwrap();
        let name = self.roster[&side].clone();
        let tail = self
            .tail
            .range(prefix.replay.ticks..self.head)
            .map(|(_, cmds)| cmds.clone())
            .collect();
        let mut checks = self.prior_prefix_hashes.clone();
        if let Some((tick, hash)) = self.snapshot {
            if checks.insert(tick, hash).is_some_and(|old| old != hash) {
                return Err("История переноса не совпала со снимком".into());
            }
        }
        if let Some((tick, hash)) = current {
            if checks.insert(tick, hash).is_some_and(|old| old != hash) {
                return Err("История переноса не совпала с текущим миром".into());
            }
        }
        let host = HostSession::resume_lan(
            prefix,
            tail,
            side,
            &self.roster,
            self.colors.clone(),
            &checks,
            cancelled,
        )?;
        Ok(MigrationRecovery {
            secure: None,
            host,
            side,
            name,
            seed,
            tick_rate,
            ticks,
        })
    }
}

fn matches_batch(replay: &Replay, tick: u64, cmds: &[Command]) -> bool {
    let start = replay.commands.partition_point(|c| c.0 < tick);
    replay.commands[start..]
        .iter()
        .take_while(|c| c.0 == tick)
        .map(|c| &c.1)
        .eq(cmds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostConfig;
    use sim::snapshot::state_hash;

    fn source() -> HostSession {
        let replay = sim::scenario::battle(1, 700, 77);
        let mut host = HostSession::new_with_start_map(
            replay.world(),
            replay.commands,
            HostConfig {
                seed: replay.seed,
                ..Default::default()
            },
            replay.map,
        );
        for tick in 0..=10 {
            host.advance(tick * crate::MS_PER_TICK);
        }
        host
    }

    fn archive() -> Archive {
        Archive {
            offered: true,
            side: Some(1),
            roster: BTreeMap::from([(0, "first".into()), (1, "second".into())]),
            ..Default::default()
        }
    }

    fn bytes(host: &HostSession, ticks: u64) -> Vec<u8> {
        bincode::serde::encode_to_vec(
            MigrationPrefix {
                replay: host.replay(),
                slots: vec![0, 1],
                scripted: vec![],
                tick_rate: 20,
                ticks,
                allow_spawn: false,
            },
            bincode::config::standard(),
        )
        .unwrap()
    }

    #[test]
    fn only_contiguous_batches_extend_prefix_and_bad_transfers_keep_it() {
        let mut host = source();
        let mut a = archive();
        let data = bytes(&host, 700);
        assert!(a.accept(&data[..data.len() / 2], 20).is_err());
        assert!(a.ready().is_err());
        a.accept(&data, 20).unwrap();
        let h = host.world().tick;
        a.batch(h + 1, &[]);
        assert_eq!(a.head, h);
        a.batch(h, &[]);
        assert_eq!(a.head, h + 2);
        a.batch(h + 3, &[]);
        assert_eq!(a.head, h + 2);
        assert!(a.accept(&data[..data.len() / 2], 20).is_err());
        assert_eq!(a.head, h + 2);
        host.advance((h + 1) * crate::MS_PER_TICK);
        let recovered = a.prepare(None).unwrap();
        assert_eq!(recovered.tick(), h + 2);
        assert_eq!(state_hash(recovered.host.world()), state_hash(host.world()));
    }

    #[test]
    fn long_tail_frontier_survives_reconnect_and_prefix_replacement() {
        const TAIL_TICKS: u64 = 100_000;
        let mut host = source();
        let mut a = archive();
        let h = host.world().tick;
        let original = bytes(&host, 0);

        // Batches can arrive while the original prefix is in flight. Leave
        // h+1 absent, including a long suffix beyond that gap.
        a.batch(h, &[]);
        for tick in h + 2..h + TAIL_TICKS {
            a.batch(tick, &[]);
        }
        assert_eq!(a.head, 0);
        a.accept(&original, 20).unwrap();
        assert_eq!(a.head, h + 1);
        assert_eq!(a.advanced_batches, 1);
        assert!(a.ready().is_ok());
        assert!(a.poll(0, 20, true).is_some());

        // Reconnect after an interrupted prefix request. The previous
        // frontier and the out-of-order suffix must still be available.
        a.disconnect();
        assert!(a.poll(1, 20, false).is_none());
        assert_eq!(a.head, h + 1);
        assert_eq!(a.advanced_batches, 1);
        host.advance((h + 1) * crate::MS_PER_TICK);
        assert_eq!(host.world().tick, h + 2);
        a.accept(&bytes(&host, 0), 20).unwrap();
        let head = h + TAIL_TICKS;
        assert_eq!(a.head, head);
        assert_eq!(a.advanced_batches, TAIL_TICKS - 1);

        // A confirmed replacement inside the continuous suffix must keep
        // its frontier, and a stale/partial replacement cannot change it.
        host.advance((h + 3) * crate::MS_PER_TICK);
        assert_eq!(host.world().tick, h + 4);
        let overlapping = bytes(&host, 0);
        a.accept(&overlapping, 20).unwrap();
        assert!(a.accept(&original, 20).is_err());
        assert!(a.accept(&overlapping[..overlapping.len() / 2], 20).is_err());
        a.batch(h + 2, &[]);
        a.batch(h + TAIL_TICKS / 2, &[]);
        assert_eq!(a.head, head);
        assert_eq!(a.advanced_batches, TAIL_TICKS - 1);

        // Frequent poll/ready checks cannot revisit the long suffix.
        for now in RETRY_MS + 1..RETRY_MS + 10_001 {
            assert!(a.poll(now, 20, true).is_none());
            assert!(a.ready().is_ok());
        }
        assert_eq!(a.advanced_batches, TAIL_TICKS - 1);

        // Another gap induces a history request; a late batch closes it
        // and both new batches are scanned exactly once.
        a.batch(head + 1, &[]);
        assert_eq!(a.head, head);
        assert!(a.poll(RETRY_MS + 10_001, 20, true).is_some());
        a.batch(head, &[]);
        a.batch(head, &[]);
        assert_eq!(a.head, head + 2);
        assert_eq!(a.advanced_batches, TAIL_TICKS + 1);
        assert!(a.ready().is_ok());
        assert!(a.poll(RETRY_MS + 12_001, 20, true).is_none());
    }

    #[test]
    fn contradictory_duplicates_and_prefix_overlap_refuse_recovery() {
        let host = source();
        let data = bytes(&host, 700);
        let mut a = archive();
        a.batch(0, &[]);
        assert!(a.accept(&data, 20).is_err());
        assert!(a.ready().is_err());

        let mut a = archive();
        a.accept(&data, 20).unwrap();
        let h = host.world().tick;
        a.batch(h, &[]);
        a.batch(h, &[Command::Stop { units: vec![] }]);
        assert!(a.ready().is_err());
    }

    #[test]
    fn invalid_replay_hash_is_rejected_on_confirmation() {
        let host = source();
        let mut a = archive();
        a.accept(&bytes(&host, 700), 20).unwrap();
        Arc::make_mut(a.prefix.as_mut().unwrap())
            .replay
            .expected_hash ^= 1;
        assert!(a.prepare(None).is_err());
    }
}
