//! Сообщения протокола и кодек (bincode standard, как у снапшота ядра).
//! Работает поверх reliable-ordered транспорта; чанкование снапшота — здесь,
//! в протоколе: на фрагментацию транспорта не полагаемся.

use serde::{Deserialize, Serialize};
use sim::Command;

/// Ошибки кодека протокола (по образцу `sim::snapshot::SnapshotError`).
#[derive(Debug)]
pub enum NetError {
    Encode(String),
    Decode(String),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::Encode(e) => write!(f, "net encode: {e}"),
            NetError::Decode(e) => write!(f, "net decode: {e}"),
        }
    }
}

impl std::error::Error for NetError {}

fn config() -> impl bincode::config::Config {
    bincode::config::standard()
}

fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, NetError> {
    bincode::serde::encode_to_vec(msg, config()).map_err(|e| NetError::Encode(e.to_string()))
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, NetError> {
    let (msg, _len) = bincode::serde::decode_from_slice(
        bytes,
        bincode::config::standard().with_limit::<{ 8 * 1024 * 1024 }>(),
    )
    .map_err(|e| NetError::Decode(e.to_string()))?;
    Ok(msg)
}

/// Клиент → хост.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Рукопожатие. Несовпадение proto или replay_version → Refuse.
    /// После Welcome точный повтор Hello один раз запрашивает
    /// снапшот с хвостом без повторной выдачи слота.
    Hello {
        session: Option<u64>,
        proto: u32,
        /// Версия формата реплея/команд ядра (`sim::replay::REPLAY_VERSION`):
        /// разные версии = разная симуляция, совместимости нет.
        replay_version: u32,
        name: String,
        /// Желаемая сторона; None — первая свободная, иначе наблюдатель.
        side_hint: Option<u8>,
    },
    /// Команды БЕЗ тика — тик назначает хост (ближайший будущий).
    Commands {
        cmds: Vec<Command>,
    },
    /// Hash клиента на тике `tick % HASH_PERIOD == 0` (между step'ами).
    HashReport {
        tick: u64,
        hash: u64,
    },
    /// Вежливое отключение (слот освобождается под реджойн, как при обрыве).
    Bye,
    ClosedAck,
    ReplayRequest {
        id: u64,
    },
    /// Подтверждение каждого блока, включая последний.
    ReplayAck {
        id: u64,
        offset: u32,
    },
    Handoff(crate::handoff::Request),
    /// Локальная очередь переполнена. Нужен новый снимок и хвост.
    Resync,
    /// Клиент получил все упорядоченные блоки до этой отметки.
    SnapshotAck {
        serial: u64,
    },
}

/// Хост → клиент.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostMsg {
    /// Слот выдан. `tick_rate` — тиков в реальную секунду с учётом темпа матча.
    ///
    /// `colors` — таблица цветов сторон комнаты (`gMap.players[i].color`) в
    /// порядке сторон. Это наш аналог рассылки состава комнаты хостом:
    /// оригинал шьёт цвет в строку слота `lanid,cid,team,color,ready`
    /// (`miscext2.script:2346`) и клиент разбирает её в
    /// `map.players[i].color` (`miscext2.script:2589`). Без этой таблицы
    /// зашедший по адресу видел бы всех по умолчанию `color := ind`
    /// (`map.script:123`). Пусто — партия заведена мимо лобби, цвета
    /// остаются умолчанием.
    Welcome {
        session: u64,
        side: u8,
        tick_rate: u32,
        colors: Vec<u8>,
        /// Имена человеческих сторон, включая оставивших слот для реджойна.
        roster: Vec<(u8, String)>,
    },
    Refuse {
        reason: String,
    },
    /// Начало передачи снапшота: состояние мира на тике `tick`,
    /// `total_bytes` сжатых (zstd) байт в `chunks` чанках.
    SnapshotBegin {
        tick: u64,
        total_bytes: u64,
        chunks: u32,
    },
    SnapshotChunk {
        idx: u32,
        bytes: Vec<u8>,
    },
    /// Конец снапшота; `state_hash` — эталон восстановленного мира.
    SnapshotEnd {
        state_hash: u64,
    },
    /// Батч тика: клиент исполняет тик, только имея его батч в руках.
    Batch {
        tick: u64,
        cmds: Vec<Command>,
    },
    Info(Info),
    Closing {
        tick: u64,
        hash: u64,
        replay: bool,
    },
    ReplayChunk {
        id: u64,
        offset: u32,
        total: u32,
        hash: u64,
        bytes: Vec<u8>,
    },
    ReplayError {
        id: u64,
        reason: String,
    },
    /// Этот играющий LAN-гость может запросить историю для переноса.
    MigrationAvailable,
    Handoff(crate::handoff::Response),
    /// Голова зафиксирована. Досылаем снимок и хвост перед Closing.
    PendingClosing,
    /// Запрос подтверждения после очередной группы блоков большого снимка.
    SnapshotFence {
        serial: u64,
    },
}

/// Уведомления хоста (для UI и логов).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Info {
    Joined {
        name: String,
        side: u8,
    },
    Left {
        name: String,
        side: u8,
    },
    /// Хост увидел расхождение hash у ПОЛУЧАТЕЛЯ на тике `tick`.
    Desync {
        tick: u64,
    },
    /// Дальше идёт снапшот-лечение: текущий мир получателя будет заменён.
    Healing,
}

impl ClientMsg {
    pub fn encode(&self) -> Result<Vec<u8>, NetError> {
        encode(self)
    }

    pub fn decode(bytes: &[u8]) -> Result<ClientMsg, NetError> {
        decode(bytes)
    }
}

impl HostMsg {
    pub fn encode(&self) -> Result<Vec<u8>, NetError> {
        encode(self)
    }

    pub fn decode(bytes: &[u8]) -> Result<HostMsg, NetError> {
        decode(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_client_msg() {
        let m = ClientMsg::Hello {
            session: None,
            proto: crate::PROTO_VERSION,
            replay_version: sim::replay::REPLAY_VERSION,
            name: "red".into(),
            side_hint: Some(0),
        };
        let bytes = m.encode().unwrap();
        assert_eq!(ClientMsg::decode(&bytes).unwrap(), m);
    }

    #[test]
    fn roundtrip_host_msg() {
        let m = HostMsg::Batch {
            tick: 42,
            cmds: vec![sim::Command::Stop { units: vec![] }],
        };
        let bytes = m.encode().unwrap();
        assert_eq!(HostMsg::decode(&bytes).unwrap(), m);
    }

    #[test]
    fn garbage_is_decode_error() {
        assert!(matches!(
            HostMsg::decode(&[0xFF, 0xFF, 0xFF]),
            Err(NetError::Decode(_))
        ));
    }
}
