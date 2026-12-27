//! Смена хоста и транспорта в потоке симуляции.
use super::*;
use crate::hostctl::{HostEvent, HostHandle};
use net::udp::{Invitation, LocalHostLink, MatchReturn};

#[cfg(test)]
mod tests;

pub(super) struct Connection {
    pub session: ClientSession,
    pub transport: Option<UdpClientTransport>,
    pub invitation: Option<Invitation>,
    pub local_host: Option<LocalHostLink>,
    pub addr: SocketAddr,
    pub addr_label: String,
}

impl Connection {
    pub fn new(
        addr: SocketAddr,
        addr_label: String,
        name: String,
        side: Option<u8>,
        local_host: Option<LocalHostLink>,
        transport: Option<UdpClientTransport>,
    ) -> Self {
        let session = match &transport {
            Some(t) => ClientSession::from_transport(name, side, t),
            None => ClientSession::new(name, side),
        };
        let invitation = transport.as_ref().and_then(UdpClientTransport::invitation);
        Self {
            session,
            transport,
            invitation,
            local_host,
            addr,
            addr_label,
        }
    }

    pub fn flush(&mut self, log_hashes: bool, out: &mut Vec<SimOut>) {
        if let Some(tr) = self.transport.as_mut() {
            for msg in self.session.drain_outbox() {
                if log_hashes {
                    if let net::ClientMsg::HashReport { tick, hash } = &msg {
                        println!(
                            "CR_STATE_HASH side={} tick={tick} hash={hash:016x} period={}",
                            self.session.side().unwrap_or(net::SIDE_OBSERVER),
                            net::HASH_PERIOD
                        );
                    }
                }
                match msg.encode() {
                    Ok(bytes) => tr.send(SERVER_PEER, bytes),
                    Err(e) => out.push(SimOut::Log(format!("encode: {e}"))),
                }
            }
            tr.flush();
        }
    }

    fn redirect(&mut self, entry: MatchReturn) -> Result<(), String> {
        let transport = entry
            .connect()
            .map_err(|e| format!("Подключение к преемнику: {e}"))?;
        let addr = entry.address();
        *self = Self::new(
            addr,
            addr.to_string(),
            entry.name().to_owned(),
            Some(entry.side()),
            None,
            Some(transport),
        );
        Ok(())
    }
}

struct PendingHost {
    host: HostHandle,
    name: String,
    side: u8,
    secure: Option<SocketAddr>,
}

#[derive(Default)]
pub(super) struct Handoff {
    pending: Option<PendingHost>,
    return_outcome: ReturnOutcome,
    status: Option<MigrationStatus>,
    notice: Option<String>,
    show_until: Option<Instant>,
    old_route: Option<Ipv4Addr>,
}

impl Handoff {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn init(addr: SocketAddr) -> Self {
        Self {
            old_route: route_ipv4(addr),
            ..Default::default()
        }
    }

    /// После входящих событий, включая реконнект и паузу. При смене сервера
    /// сбрасываем работу, относящуюся к предыдущей сессии.
    pub fn step(
        &mut self,
        c: &mut Connection,
        shared: &Shared,
        out: &mut Vec<SimOut>,
        download: &mut Option<mpsc::Sender<ReplayResult>>,
    ) -> bool {
        let confirm = shared.migration_request.swap(false, Ordering::Relaxed);
        c.session.poll_migration();
        let redirect = c.session.take_redirect();
        let committed = c.session.migration_committed();
        if self.pending.is_some() {
            return self.finish_host(c, shared, out, download);
        }
        if let Some(entry) = redirect {
            self.begin_internet(&c.session);
            c.flush(false, out);
            self.reset(shared, out, download);
            self.return_outcome = ReturnOutcome::Redirected(Box::new(entry.clone()));
            if let Err(reason) = c.redirect(entry) {
                self.fail(c, reason, true);
            }
            return true;
        }
        let requested = confirm && c.local_host.is_none() && c.session.migration_available();
        if !committed && !requested {
            if !c.session.migration_available()
                && c.session.state() != ClientState::Connecting
                && matches!(self.status, Some(MigrationStatus::Failed { .. }))
            {
                self.status = None;
            }
            return false;
        }
        self.status = Some(MigrationStatus::Starting);
        let internet = c.session.migration_notice().is_some() || committed;
        if internet {
            self.begin_internet(&c.session);
        } else {
            self.old_route = route_ipv4(c.addr).or(self.old_route);
        }
        c.flush(false, out);
        match c.session.prepare_migration().and_then(|recovery| {
            let name = recovery.name().to_owned();
            let side = recovery.side();
            let secure = recovery.secure_address();
            if internet && secure.is_none() {
                return Err("Нет защищённого транспорта для продолжения матча".into());
            }
            let host = shared.launch_migrated(c.addr.port(), recovery)?;
            Ok(PendingHost {
                host,
                name,
                side,
                secure,
            })
        }) {
            Ok(host) => {
                self.pending = Some(host);
                c.transport = None;
                shared.budget.store(0, Ordering::Relaxed);
            }
            Err(reason) => self.fail(c, reason, internet),
        }
        if internet {
            self.reset(shared, out, download);
            return true;
        }
        false
    }

    fn begin_internet(&mut self, session: &ClientSession) {
        self.notice = Some(
            session
                .migration_notice()
                .unwrap_or("Перенос матча")
                .to_owned(),
        );
        self.show_until = None;
        self.status = None;
    }

    fn finish_host(
        &mut self,
        c: &mut Connection,
        shared: &Shared,
        out: &mut Vec<SimOut>,
        download: &mut Option<mpsc::Sender<ReplayResult>>,
    ) -> bool {
        let Some(event) = self.pending.as_ref().and_then(|p| p.host.try_event()) else {
            return false;
        };
        let PendingHost {
            host,
            name,
            side,
            secure,
        } = self.pending.take().unwrap();
        let bound = match event {
            HostEvent::Listening(bound) => bound,
            HostEvent::Finished(result) => {
                self.fail(
                    c,
                    result
                        .err()
                        .unwrap_or_else(|| "Хост завершился, не открыв порт".into()),
                    secure.is_some(),
                );
                return false;
            }
        };
        let target = SocketAddr::from(([127, 0, 0, 1], bound.port()));
        if secure.is_some_and(|expected| expected != target || host.local_host.is_none()) {
            self.fail(c, "Не совпал адрес защищённого сервера".into(), true);
            return false;
        }
        let link = host.local_host.clone();
        match UdpClientTransport::connect_with_host(target, link.as_ref()) {
            Ok(t) => {
                c.session.retire_return();
                self.return_outcome = ReturnOutcome::Retired;
                *c = Connection::new(target, target.to_string(), name, Some(side), link, Some(t));
                if secure.is_none() {
                    self.status = Some(hosted_status(bound, self.old_route));
                }
                self.reset(shared, out, download);
                *lock(&shared.migrated_host) = Some(host);
                true
            }
            Err(e) => {
                self.fail(
                    c,
                    format!("Подключение к новому хосту: {e}"),
                    secure.is_some(),
                );
                false
            }
        }
    }

    fn reset(
        &self,
        shared: &Shared,
        out: &mut Vec<SimOut>,
        download: &mut Option<mpsc::Sender<ReplayResult>>,
    ) {
        shared.budget.store(0, Ordering::Relaxed);
        let mut queue = lock(&shared.outbox);
        shared.input_stopped.store(true, Ordering::Relaxed);
        let rejected = !queue.is_empty();
        queue.clear();
        drop(queue);
        out.clear();
        // Stop и Commit могут пройти между двумя чтениями журнала кадром.
        lock(&shared.inbox).retain(|item| {
            matches!(item, SimOut::Log(text) if text == ORDER_REJECTED || text == ORDERS_REJECTED)
        });
        if rejected {
            out.push(SimOut::Log(ORDERS_REJECTED.into()));
        }
        lock(&shared.frame).world = None;
        let request = lock(&shared.replay).request.take();
        for tx in download.take().into_iter().chain(request) {
            let _ = tx.send(Err("Сессия перенесена".into()));
        }
    }

    pub fn return_outcome(self, session: &ClientSession) -> ReturnOutcome {
        if session.closing() || session.closed() {
            ReturnOutcome::Retired
        } else {
            self.return_outcome
        }
    }

    fn fail(&mut self, c: &mut Connection, reason: String, internet: bool) {
        if internet {
            // После передачи старый адрес и открытый LAN недопустимы.
            c.transport = None;
            c.session.refuse_connection(reason.clone());
            self.notice = None;
        }
        self.status = Some(MigrationStatus::Failed {
            reason,
            retry: !internet && c.session.migration_available(),
        });
    }

    pub fn update_status(&mut self, mirror: &mut Mirror) {
        if let Some(status) = &self.status {
            mirror.migration = status.clone();
        } else if let Some(notice) = &self.notice {
            if mirror.state.is_terminal() || mirror.closed {
                self.notice = None;
                return;
            }
            let stage = if self.pending.is_some() {
                "Восстановление матча"
            } else if mirror.state == ClientState::Live {
                let until = self
                    .show_until
                    .get_or_insert_with(|| Instant::now() + Duration::from_secs(5));
                if Instant::now() >= *until {
                    self.notice = None;
                    return;
                }
                "Матч продолжен"
            } else {
                "Подключение к преемнику"
            };
            mirror.migration = MigrationStatus::Internet {
                label: format!("{stage} · {notice}"),
                confirm: false,
            };
        }
    }
}
