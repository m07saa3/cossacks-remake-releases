//! MemNet — детерминированный транспорт в памяти для тестов: «звезда»
//! хост ↔ клиенты, доставка с настраиваемой задержкой в «шагах», kill/revive
//! для симуляции обрыва и реджойна. Никаких потоков и часов: время двигается
//! вручную ([`MemNet::step`]), порядок доставки полностью воспроизводим.

use crate::transport::{PeerId, Transport, TransportEvent};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// PeerId хостового конца «звезды»: клиенты видят хоста под этим id.
pub const HOST_PEER: PeerId = 0;

#[derive(Default)]
struct Endpoint {
    alive: bool,
    /// Управляющие события (Connected/Disconnected) — доставка мгновенная.
    ctrl: VecDeque<TransportEvent>,
    /// Сообщения: (шаг доставки, отправитель, байты). Задержка у всех
    /// одинаковая, поэтому очередь упорядочена по шагу доставки.
    inbox: VecDeque<(u64, PeerId, Vec<u8>)>,
}

struct Hub {
    now: u64,
    delay: u64,
    endpoints: BTreeMap<PeerId, Endpoint>,
}

/// Сеть целиком (хаб). Концы линков раздаёт [`MemNet::endpoint`].
pub struct MemNet {
    hub: Rc<RefCell<Hub>>,
}

/// Взгляд одного участника (хоста или клиента) на сеть; реализует
/// [`Transport`]. Клонируем — все клоны смотрят в один хаб.
#[derive(Clone)]
pub struct MemEndpoint {
    hub: Rc<RefCell<Hub>>,
    me: PeerId,
}

impl MemNet {
    /// `delay` — задержка доставки сообщений в шагах [`MemNet::step`]
    /// (0 = доступно на ближайшем poll). Хостовый конец существует сразу.
    pub fn new(delay: u64) -> Self {
        let mut endpoints = BTreeMap::new();
        endpoints.insert(
            HOST_PEER,
            Endpoint {
                alive: true,
                ..Endpoint::default()
            },
        );
        MemNet {
            hub: Rc::new(RefCell::new(Hub {
                now: 0,
                delay,
                endpoints,
            })),
        }
    }

    /// Конец линка для участника `me` (HOST_PEER — конец хоста).
    pub fn endpoint(&self, me: PeerId) -> MemEndpoint {
        MemEndpoint {
            hub: Rc::clone(&self.hub),
            me,
        }
    }

    pub fn host_endpoint(&self) -> MemEndpoint {
        self.endpoint(HOST_PEER)
    }

    /// Подключить клиента: обе стороны получают Connected.
    pub fn connect(&mut self, peer: PeerId) {
        assert_ne!(peer, HOST_PEER, "HOST_PEER зарезервирован за хостом");
        let mut hub = self.hub.borrow_mut();
        let ep = hub.endpoints.entry(peer).or_default();
        ep.alive = true;
        ep.ctrl.push_back(TransportEvent::Connected(HOST_PEER));
        hub.endpoints
            .get_mut(&HOST_PEER)
            .expect("хостовый конец существует всегда")
            .ctrl
            .push_back(TransportEvent::Connected(peer));
    }

    /// Обрыв клиента: всё в полёте в обе стороны выбрасывается, обе стороны
    /// получают Disconnected (свои недоставленные события клиент тоже теряет).
    pub fn kill(&mut self, peer: PeerId) {
        let mut hub = self.hub.borrow_mut();
        if let Some(ep) = hub.endpoints.get_mut(&peer) {
            ep.alive = false;
            ep.ctrl.clear();
            ep.inbox.clear();
            ep.ctrl.push_back(TransportEvent::Disconnected(HOST_PEER));
        }
        if let Some(host) = hub.endpoints.get_mut(&HOST_PEER) {
            host.inbox.retain(|(_, from, _)| *from != peer);
            host.ctrl.push_back(TransportEvent::Disconnected(peer));
        }
    }

    /// Повторное подключение того же peer'а (реджойн) — новые Connected.
    pub fn revive(&mut self, peer: PeerId) {
        self.connect(peer);
    }

    /// Продвинуть время доставки на один шаг.
    pub fn step(&mut self) {
        self.hub.borrow_mut().now += 1;
    }
}

impl Transport for MemEndpoint {
    fn send(&mut self, peer: PeerId, bytes: Vec<u8>) {
        let mut hub = self.hub.borrow_mut();
        let sender_alive = hub.endpoints.get(&self.me).is_some_and(|e| e.alive);
        if !sender_alive {
            return; // мёртвый конец в сеть не пишет
        }
        let deliver_at = hub.now + hub.delay;
        let me = self.me;
        if let Some(to) = hub.endpoints.get_mut(&peer) {
            if to.alive {
                to.inbox.push_back((deliver_at, me, bytes));
            }
        }
    }

    fn poll(&mut self) -> Vec<TransportEvent> {
        let mut hub = self.hub.borrow_mut();
        let now = hub.now;
        let Some(ep) = hub.endpoints.get_mut(&self.me) else {
            return Vec::new();
        };
        let mut out: Vec<TransportEvent> = ep.ctrl.drain(..).collect();
        while ep.inbox.front().is_some_and(|(at, _, _)| *at <= now) {
            let (_, from, bytes) = ep.inbox.pop_front().expect("front проверен");
            out.push(TransportEvent::Message(from, bytes));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_and_ordered_delivery() {
        let mut net = MemNet::new(0);
        net.connect(1);
        let mut host = net.host_endpoint();
        let mut client = net.endpoint(1);
        assert_eq!(host.poll(), vec![TransportEvent::Connected(1)]);
        assert_eq!(client.poll(), vec![TransportEvent::Connected(HOST_PEER)]);

        client.send(HOST_PEER, vec![1]);
        client.send(HOST_PEER, vec![2]);
        assert_eq!(
            host.poll(),
            vec![
                TransportEvent::Message(1, vec![1]),
                TransportEvent::Message(1, vec![2]),
            ]
        );
    }

    #[test]
    fn delay_holds_messages() {
        let mut net = MemNet::new(2);
        net.connect(1);
        let mut host = net.host_endpoint();
        let mut client = net.endpoint(1);
        host.poll();
        client.poll();

        host.send(1, vec![7]);
        assert!(client.poll().is_empty(), "до задержки сообщений нет");
        net.step();
        assert!(client.poll().is_empty());
        net.step();
        assert_eq!(
            client.poll(),
            vec![TransportEvent::Message(HOST_PEER, vec![7])]
        );
    }

    #[test]
    fn kill_drops_in_flight_and_notifies_both() {
        let mut net = MemNet::new(1);
        net.connect(1);
        let mut host = net.host_endpoint();
        let mut client = net.endpoint(1);
        host.poll();
        client.poll();

        client.send(HOST_PEER, vec![9]); // в полёте
        host.send(1, vec![8]); // в полёте
        net.kill(1);
        net.step();
        assert_eq!(host.poll(), vec![TransportEvent::Disconnected(1)]);
        assert_eq!(client.poll(), vec![TransportEvent::Disconnected(HOST_PEER)]);
        // мёртвый конец не шлёт
        client.send(HOST_PEER, vec![10]);
        net.step();
        assert!(host.poll().is_empty());

        net.revive(1);
        assert_eq!(host.poll(), vec![TransportEvent::Connected(1)]);
        assert_eq!(client.poll(), vec![TransportEvent::Connected(HOST_PEER)]);
    }
}
