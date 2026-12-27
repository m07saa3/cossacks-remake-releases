//! Сетевой слой M2 — командный поток хоста (ADR-0009, docs/design/m2-net.md).
//!
//! Здесь только чистая синхронная логика: сессии принимают `now_ms` и байты,
//! часы и сокеты живут в бинарниках. Хост ([`HostSession`]) — единственный
//! владелец порядка команд и времени; клиент ([`ClientSession`]) — чистый
//! детерминированный исполнитель его потока батчей. Транспорт — трейт
//! [`Transport`] (семантика reliable-ordered): в тестах — детерминированный
//! [`MemNet`], в бою — UDP поверх renet ([`udp`]).

pub mod client;
mod handoff;
pub mod host;
pub mod mem;
mod migration;
pub mod protocol;
mod replay_transfer;
pub mod room;
pub mod transport;
pub mod udp;

pub use client::{ClientEvent, ClientSession, ClientState};
pub use host::{HostConfig, HostSession};
pub use mem::MemNet;
pub use migration::MigrationRecovery;
pub use protocol::{ClientMsg, HostMsg, Info, NetError};
pub use transport::{PeerId, Transport, TransportEvent};
pub use udp::{UdpClientTransport, UdpServerTransport};

/// Версия протокола: несовпадение в Hello → Refuse.
///
/// 2 — в `Welcome` поехала таблица цветов комнаты (`HostMsg::Welcome::colors`):
/// формат сообщения изменился, старый клиент раскодировал бы его мусором.
/// 3 — имена сторон в Welcome, запрос и подтверждения порций повтора.
/// 4 — идентификатор сессии и подтверждаемое завершение.
/// 5 — независимая реплика истории для ручного переноса LAN-хоста.
/// 6 — защищённое назначение преемника и подтверждение границы передачи.
/// 7 — упорядоченная остановка ввода перед передачей, запрос нового снимка.
/// 8 — предупреждение о закрытии при незавершённом снимке или хвосте.
/// 9 — подтверждение приёма окна снимка на уровне сессии.
pub const PROTO_VERSION: u32 = 9;
/// Период hash-сверки: клиент шлёт HashReport на тиках `% HASH_PERIOD == 0`
/// (hash считается между step'ами, когда `world.tick == T`).
pub const HASH_PERIOD: u64 = 32;
/// Период чекпойнтов хоста (снапшот + zstd) — база реджойна и лечения.
pub const CHECKPOINT_PERIOD: u64 = 256;
/// Максимум тиков хоста за один advance; больший дрейф сдвигает расписание.
pub const CATCHUP_MAX: u64 = 4;
/// Максимум тиков клиента за один poll в Live (в CatchingUp — без капа).
pub const LIVE_MAX: u64 = 4;
/// Размер чанка снапшота: чанкование — в протоколе, не в транспорте.
pub const SNAPSHOT_CHUNK: usize = 64 * 1024;
/// «Сторона» наблюдателя: слота нет, команды дропаются хостом.
pub const SIDE_OBSERVER: u8 = 255;

/// Миллисекунд на тик симуляции (20 Гц).
pub const MS_PER_TICK: u64 = 1000 / sim::TICK_RATE as u64;
