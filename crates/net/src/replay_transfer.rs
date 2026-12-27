//! Один блок в полёте на матч. Следующий блок только после ACK.
//! Время сетевое, независимо от расписания симуляции.
use crate::{ClientMsg, HostMsg, PeerId};
use sim::replay::Replay;

const BLOCK: usize = 64 * 1024;
// id 0 — финальный zstd-поток. Блок с запасом помещается в приёмный
// буфер UDP Windows даже с заголовками пакетов и подтверждениями.
fn block_size(id: u64) -> usize {
    if id == 0 {
        24 * 1024
    } else {
        BLOCK
    }
}
const MAX: usize = 64 * 1024 * 1024;
const IDLE_MS: u64 = 15_000;
const MAX_MS: u64 = 180_000;

// FNV-1a 64 для контроля целостности, не аутентификация.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

struct Buffer(Vec<u8>);

impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX - self.0.len() {
            return Err(std::io::Error::other("Повтор превышает 64 МиБ"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct Transfer<B = Vec<u8>> {
    id: u64,
    total: u32,
    hash: u64,
    bytes: B,
    offset: usize,
    started: u64,
    progress: u64,
}

impl<B> Transfer<B> {
    fn expired(&self, now: u64) -> bool {
        now.saturating_sub(self.progress) >= IDLE_MS || now.saturating_sub(self.started) >= MAX_MS
    }
}
impl Transfer<std::sync::Arc<Vec<u8>>> {
    fn next(&mut self) -> HostMsg {
        let start = self.offset;
        self.offset = (start + block_size(self.id)).min(self.bytes.len());
        HostMsg::ReplayChunk {
            id: self.id,
            offset: start as u32,
            total: self.total,
            hash: self.hash,
            bytes: self.bytes[start..self.offset].to_vec(),
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Upload {
    active: Option<(PeerId, Transfer<std::sync::Arc<Vec<u8>>>)>,
    now: u64,
    retry_at: u64,
}

impl Upload {
    pub fn for_peer(&self, peer: PeerId) -> Self {
        let mut upload = self.clone();
        if let Some((id, _)) = &mut upload.active {
            *id = peer;
        }
        upload
    }

    pub fn now(&self) -> u64 {
        self.now
    }

    pub fn busy(&self) -> bool {
        self.active.is_some() || self.now < self.retry_at
    }

    pub fn start(&mut self, peer: PeerId, id: u64, replay: &Replay) -> HostMsg {
        self.start_value(peer, id, replay)
    }

    pub fn start_value(&mut self, peer: PeerId, id: u64, value: &impl serde::Serialize) -> HostMsg {
        self.retry_at = self.now.saturating_add(1000);
        let mut buf = Buffer(Vec::new());
        // Тот же формат, что Replay::encode, с ограничением уже при сериализации.
        if let Err(e) =
            bincode::serde::encode_into_std_write(value, &mut buf, bincode::config::standard())
        {
            return HostMsg::ReplayError {
                id,
                reason: format!("Ошибка записи повтора: {e}"),
            };
        }
        let hash = checksum(&buf.0);
        if id == 0 {
            buf.0 = match zstd::bulk::compress(&buf.0, 1) {
                Ok(bytes) if bytes.len() <= MAX => bytes,
                _ => {
                    return HostMsg::ReplayError {
                        id,
                        reason: "Не удалось сжать итоговый повтор".into(),
                    }
                }
            };
        }
        let mut tx = Transfer {
            id,
            total: buf.0.len() as u32,
            hash,
            bytes: std::sync::Arc::new(buf.0),
            offset: 0,
            started: self.now,
            progress: self.now,
        };
        let msg = tx.next();
        self.active = Some((peer, tx));
        msg
    }

    pub fn ack(&mut self, peer: PeerId, id: u64, offset: u32) -> Option<HostMsg> {
        let (owner, tx) = self.active.as_mut()?;
        if *owner != peer || tx.id != id {
            return None;
        }
        if offset as usize != tx.offset {
            self.active = None;
            return Some(HostMsg::ReplayError {
                id,
                reason: "Неверное подтверждение блока повтора".into(),
            });
        }
        if offset == tx.total {
            self.active = None;
            return None;
        }
        tx.progress = self.now;
        Some(tx.next())
    }

    pub fn disconnect(&mut self, peer: PeerId) {
        if self.active.as_ref().is_some_and(|(p, _)| *p == peer) {
            self.active = None;
        }
    }

    pub fn poll(&mut self, now: u64) {
        self.now = now;
        if self.active.as_ref().is_some_and(|(_, tx)| tx.expired(now)) {
            self.active = None;
        }
    }
}

#[derive(Default)]
pub(crate) struct Download {
    active: Option<Transfer>,
    pub result: Option<Result<Vec<u8>, String>>,
    now: u64,
    id: u64,
}

impl Download {
    pub fn final_download(&self) -> Self {
        let mut rx = Self {
            now: self.now,
            ..Default::default()
        };
        rx.begin(); // id 0 зарезервирован за итогом
        rx
    }

    pub fn start(&mut self) -> Result<ClientMsg, String> {
        self.start_with_kind(0)
    }

    pub fn start_migration(&mut self) -> Result<ClientMsg, String> {
        self.start_with_kind(crate::migration::MIGRATION_ID)
    }

    fn start_with_kind(&mut self, kind: u64) -> Result<ClientMsg, String> {
        if self.active.is_some() || self.result.is_some() {
            return Err("Запись повтора уже запрошена".into());
        }
        self.id = (self.id.wrapping_add(1) & !crate::migration::MIGRATION_ID).max(1) | kind;
        self.begin();
        Ok(ClientMsg::ReplayRequest { id: self.id })
    }

    fn begin(&mut self) {
        self.active = Some(Transfer {
            id: self.id,
            total: 0,
            hash: 0,
            bytes: Vec::new(),
            offset: 0,
            started: self.now,
            progress: self.now,
        });
    }

    pub fn abort(&mut self, reason: &str) {
        if self.active.take().is_some() {
            self.result = Some(Err(reason.into()));
        }
    }

    pub fn failed(&mut self, id: u64, reason: String) {
        if self.id == id {
            self.abort(&reason);
        }
    }

    pub fn poll(&mut self, now: u64) {
        self.now = now;
        if self.active.as_ref().is_some_and(|rx| rx.expired(now)) {
            self.abort("Истекло время ожидания повтора");
        }
    }

    pub fn chunk(
        &mut self,
        id: u64,
        offset: u32,
        total: u32,
        hash: u64,
        bytes: Vec<u8>,
    ) -> Option<ClientMsg> {
        let rx = self.active.as_mut()?;
        if rx.id != id {
            return None;
        }
        if rx.bytes.is_empty() {
            rx.total = total;
            rx.hash = hash;
        }
        if offset as usize != rx.bytes.len()
            || total != rx.total
            || total as usize > MAX
            || offset >= total
            || bytes.len() != block_size(id).min((total - offset) as usize)
            || hash != rx.hash
        {
            self.abort("Неверный размер, порядок или хеш блоков повтора");
            return None;
        }
        rx.bytes.extend_from_slice(&bytes);
        rx.progress = self.now;
        let offset = rx.bytes.len() as u32;
        if offset == total {
            let rx = self.active.take().unwrap();
            self.result = Some(verify_bytes(id, rx.bytes, hash));
        }
        Some(ClientMsg::ReplayAck { id, offset })
    }
}

fn verify_bytes(id: u64, mut bytes: Vec<u8>, hash: u64) -> Result<Vec<u8>, String> {
    if id == 0 {
        let size = zstd::zstd_safe::get_frame_content_size(&bytes)
            .ok()
            .flatten()
            .filter(|n| *n > 0 && *n <= MAX as u64)
            .ok_or("Недопустимый размер итогового повтора")? as usize;
        bytes = zstd::bulk::decompress(&bytes, size).map_err(|e| e.to_string())?;
        if bytes.len() != size {
            return Err("Не совпал размер итогового повтора".into());
        }
    }
    if checksum(&bytes) != hash {
        return Err("Не совпала контрольная сумма повтора".into());
    }
    Ok(bytes)
}
