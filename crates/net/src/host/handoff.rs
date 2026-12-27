//! One reservation per secure match. Peer IDs change on reconnect, rows do not.
use super::*;
use crate::handoff::{self, Attempt, Grant, Member, Request, Response};
use crate::udp::{returns, MatchReturn};
use crate::{Transport, TransportEvent, UdpServerTransport};
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub(crate) struct Plan {
    members: Vec<Member>,
    rights: BTreeMap<u64, u8>,
    local: u8,
    tried: BTreeSet<PeerId>,
    retry_at: Option<Instant>,
    oversized: bool,
    number: u64,
    initial_wait: Option<Instant>,
    active: Option<Active>,
}

struct Active {
    attempt: Attempt,
    peer: PeerId,
    observed: std::net::Ipv4Addr,
    started: Instant,
    grants: BTreeMap<u8, Grant>,
    routed: BTreeMap<u8, PeerId>,
    checked: BTreeMap<u8, bool>,
    local_probe: Option<returns::Probe>,
    local_record: Option<MatchReturn>,
    local_saved: bool,
    assigned: bool,
    routes_ready: bool,
    ready: bool,
    phase: Phase,
    received: BTreeSet<PeerId>,
    stopped: BTreeSet<PeerId>,
    waiting_since: Option<Instant>,
}

#[derive(PartialEq, Eq)]
enum Phase {
    Playing,
    Stopping,
    Frozen(u64, u64),
    Committed,
}

impl Plan {
    #[cfg(test)]
    pub(crate) fn expire_attempt(&mut self, assigned: bool) {
        let active = self.active.as_mut().unwrap();
        active.assigned = assigned;
        active.ready = false;
        active.started = Instant::now() - Duration::from_secs(if assigned { 181 } else { 41 });
    }

    #[cfg(test)]
    pub(crate) fn expire_cooldown(&mut self) {
        self.retry_at = Some(Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn attempt(&self) -> Option<Attempt> {
        self.active.as_ref().map(|a| a.attempt)
    }

    fn member(&self, row: u8) -> &Member {
        self.members.iter().find(|m| m.row == row).unwrap()
    }

    pub(super) fn local_name(&self) -> &str {
        &self.member(self.local).name
    }

    pub(super) fn remote_side(&self, peer: PeerId) -> Option<u8> {
        self.rights
            .get(&(peer >> 8))
            .map(|&row| self.member(row).side)
    }

    pub(super) fn candidate(&self, peer: PeerId) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.peer == peer && !a.grants.is_empty())
    }

    fn row(&self, peer: PeerId, local: Option<PeerId>) -> Option<u8> {
        if local == Some(peer) {
            Some(self.local)
        } else {
            self.rights.get(&(peer >> 8)).copied()
        }
    }
}

impl Active {
    fn local_notice(&self, plan: &Plan) -> Response {
        let name = &plan.member(self.attempt.candidate).name;
        let route = if self.checked[&plan.local] {
            "Маршрут UDP проверен"
        } else {
            "Маршрут UDP недоступен"
        };
        let persistence = if self.local_saved {
            ""
        } else {
            ". Возврат только до закрытия игры"
        };
        Response::Notice(format!("Преемник: {name}. {route}{persistence}"))
    }

    fn assignment(&self, members: &[Member], local: u8) -> Response {
        Response::Assigned {
            attempt: self.attempt,
            candidate_name: members
                .iter()
                .find(|m| m.row == self.attempt.candidate)
                .unwrap()
                .name
                .clone(),
            remote: self.checked[&local],
        }
    }

    fn accept(&mut self, members: &[Member], grants: Vec<Grant>) -> bool {
        if !self.grants.is_empty() || grants.len() + 1 != members.len() {
            return false;
        }
        let mut identity = None;
        let mut routes = None;
        for grant in grants {
            let row = grant.member.row;
            if grant.attempt != self.attempt
                || !members.contains(&grant.member)
                || row == self.attempt.candidate
                || self.grants.contains_key(&row)
                || *identity.get_or_insert(grant.target) != grant.target
            {
                return false;
            }
            let Ok(entries) = returns::entries(grant.clone(), false) else {
                return false;
            };
            let addresses: Vec<_> = entries.iter().map(MatchReturn::address).collect();
            let local_only = addresses[0].ip().is_loopback()
                && members.iter().filter(|m| m.side != SIDE_OBSERVER).count() == 2;
            if !local_only
                && !addresses
                    .iter()
                    .any(|addr| addr.ip() == IpAddr::V4(self.observed))
                || routes.get_or_insert(addresses.clone()) != &addresses
                || handoff::seat(members, self.attempt, row)
                    != Some((entries[0].right() >> 48) as u8)
            {
                return false;
            }
            self.grants.insert(row, grant);
        }
        true
    }
}

impl HostSession {
    pub(super) fn handoff_welcome(&mut self, peer: PeerId) {
        let Some(plan) = &self.handoff else { return };
        let Some(row) = plan.row(peer, self.local_peer) else {
            return;
        };
        let active = plan
            .active
            .as_ref()
            .filter(|a| a.attempt.candidate != row || a.peer == peer);
        self.outbox.push((
            peer,
            HostMsg::Handoff(Response::Current(active.map(|a| a.attempt))),
        ));
        if let Some(a) = active.filter(|a| a.assigned && row == plan.local) {
            self.outbox
                .push((peer, HostMsg::Handoff(a.local_notice(plan))));
        }
    }
    pub(crate) fn set_internet_roster(
        &mut self,
        members: Vec<Member>,
        rights: BTreeMap<u64, u8>,
        local: u8,
    ) {
        self.handoff = Some(Plan {
            members,
            rights,
            local,
            tried: BTreeSet::new(),
            retry_at: None,
            oversized: false,
            number: 0,
            initial_wait: None,
            active: None,
        });
    }

    pub(crate) fn install_reserve(
        &mut self,
        members: Vec<Member>,
        grants: &[Grant],
        local: u8,
    ) -> Result<(), String> {
        let mut rights = BTreeMap::new();
        let mut names = BTreeMap::new();
        for grant in grants {
            let id = returns::entries(grant.clone(), false).map_err(|e| e.to_string())?[0].right();
            rights.insert(id, grant.member.row);
            names.insert(id, grant.member.name.clone());
        }
        self.room_observers = members
            .iter()
            .filter(|m| m.side == SIDE_OBSERVER)
            .map(|m| m.name.clone())
            .collect();
        self.internet_names = Some(names);
        self.set_internet_roster(members, rights, local);
        Ok(())
    }

    fn tell(&mut self, peer: PeerId, msg: Response) {
        self.outbox.push((peer, HostMsg::Handoff(msg)));
    }

    fn notify(&mut self, msg: Response) {
        self.outbox.extend(
            self.peers
                .iter()
                .filter(|(_, p)| p.welcomed)
                .map(|(&peer, _)| (peer, HostMsg::Handoff(msg.clone()))),
        );
    }

    pub(super) fn migration_too_large(&mut self) {
        if let Some(plan) = &mut self.handoff {
            plan.oversized = true;
            self.cancel_handoff();
            self.notify(Response::Notice("История переноса превышает 64 МиБ".into()));
        }
    }

    fn cancel_handoff(&mut self) {
        let Some(active) = self.handoff.as_mut().and_then(|p| p.active.take()) else {
            return;
        };
        if let Some(record) = active.local_record {
            record.remove();
        }
        self.migration_upload.disconnect(active.peer);
        let plan = self.handoff.as_mut().unwrap();
        plan.retry_at =
            Some(Instant::now() + Duration::from_secs(if plan.oversized { 60 } else { 5 }));
        self.notify(Response::Cancel(active.attempt));
    }

    pub(super) fn handoff_request(&mut self, peer: PeerId, request: Request) {
        let Some(plan) = self.handoff.as_mut() else {
            return;
        };
        let Some(row) = plan.row(peer, self.local_peer) else {
            return;
        };
        if let Request::Probe(target) = request {
            // A probe can span promotion. The reserve consumed Connected already,
            // so only the authenticated ticket and target identify this peer.
            if self.migrated
                && target == self.session
                && plan.rights.get(&(peer >> 8)) == Some(&row)
                && !self.world.match_over()
            {
                self.tell(peer, Response::Live(target));
            }
            return;
        }
        if !self.peers.get(&peer).is_some_and(|p| p.welcomed) {
            return;
        }
        let Some(a) = &mut plan.active else { return };
        match request {
            Request::Reserve { attempt, grants } if a.peer == peer && a.attempt == attempt => {
                if !a.accept(&plan.members, grants) {
                    self.cancel_handoff();
                } else {
                    self.outbox.push((peer, HostMsg::MigrationAvailable));
                }
            }
            Request::Failed(attempt)
                if a.peer == peer && a.attempt == attempt && a.phase != Phase::Committed =>
            {
                self.cancel_handoff();
            }
            Request::Checked {
                attempt, reachable, ..
            } if attempt == a.attempt && row != plan.local && a.routed.get(&row) == Some(&peer) => {
                a.checked.insert(row, reachable);
            }
            Request::Stopped(attempt) if a.attempt == attempt && a.phase == Phase::Stopping => {
                a.stopped.insert(peer);
            }
            Request::Ready(attempt) if attempt == a.attempt && a.peer == peer && a.assigned => {
                a.ready = true;
            }
            Request::Verified {
                attempt,
                tick,
                hash,
            } if a.peer == peer && a.attempt == attempt && a.phase == Phase::Frozen(tick, hash) => {
                a.phase = Phase::Committed;
                self.notify(Response::Commit(attempt));
            }
            Request::Received(attempt) if attempt == a.attempt && a.phase == Phase::Committed => {
                a.received.insert(peer);
            }
            _ => {}
        }
    }

    /// Poll after transport events, including while the simulation is paused.
    pub fn poll_handoff(&mut self, transport: &UdpServerTransport) {
        let Some(plan) = self.handoff.as_ref() else {
            return;
        };
        if !self.can_transfer() {
            self.cancel_handoff();
            return;
        }
        if let Some(a) = &plan.active {
            if matches!(a.phase, Phase::Frozen(..) | Phase::Committed) {
                return;
            }
            if !self.peers.get(&a.peer).is_some_and(|p| p.welcomed)
                || self.world.victory(a.attempt.candidate) != sim::Victory::None
                || (!a.assigned && a.started.elapsed() > Duration::from_secs(40))
                || (a.assigned && !a.ready && a.started.elapsed() > Duration::from_secs(180))
                || a.waiting_since
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(40))
            {
                self.cancel_handoff();
                return;
            }
            if a.grants.is_empty() {
                return;
            }
        }
        let peers: BTreeMap<_, _> = self
            .peers
            .iter()
            .filter(|(_, p)| p.welcomed)
            .filter_map(|(&peer, _)| Some((plan.row(peer, self.local_peer)?, peer)))
            .collect();
        if plan.active.is_some() {
            self.check_routes(transport, &peers);
            return;
        }
        let plan = self.handoff.as_mut().unwrap();
        if plan.retry_at.is_some_and(|until| Instant::now() >= until) {
            plan.tried.clear();
            plan.retry_at = None;
            plan.oversized = false;
        }
        if plan.oversized {
            return;
        }
        if !self.migrated
            && plan.number == 0
            && plan.members.iter().any(|m| {
                m.row != plan.local
                    && m.side != SIDE_OBSERVER
                    && !peers.contains_key(&m.row)
                    && self.world.victory(m.side) == sim::Victory::None
            })
            && plan.initial_wait.get_or_insert_with(Instant::now).elapsed()
                < Duration::from_millis(500)
        {
            return;
        }
        let Some((row, peer, observed)) = plan.members.iter().find_map(|m| {
            if m.row == plan.local
                || m.side == SIDE_OBSERVER
                || self.world.victory(m.side) != sim::Victory::None
            {
                return None;
            }
            let peer = *peers.get(&m.row)?;
            if plan.tried.contains(&peer) {
                return None;
            }
            let IpAddr::V4(ip) = transport.client_addr(peer)?.ip() else {
                return None;
            };
            Some((m.row, peer, ip))
        }) else {
            return;
        };
        if !handoff::valid_roster(&plan.members, row) {
            return;
        }
        plan.number += 1;
        plan.tried.insert(peer);
        let host_row = plan.local;
        let attempt = Attempt {
            source: self.session,
            number: plan.number,
            candidate: row,
        };
        plan.active = Some(Active {
            attempt,
            peer,
            observed,
            started: Instant::now(),
            grants: BTreeMap::new(),
            routed: BTreeMap::new(),
            checked: BTreeMap::new(),
            local_probe: None,
            local_record: None,
            local_saved: false,
            assigned: false,
            routes_ready: false,
            ready: false,
            phase: Phase::Playing,
            received: BTreeSet::new(),
            stopped: BTreeSet::new(),
            waiting_since: None,
        });
        let members = plan.members.clone();
        self.tell(
            peer,
            Response::Offer {
                attempt,
                host_row,
                observed,
                members,
            },
        );
    }

    fn check_routes(&mut self, transport: &UdpServerTransport, peers: &BTreeMap<u8, PeerId>) {
        let plan = self.handoff.as_mut().unwrap();
        let a = plan.active.as_mut().unwrap();
        a.routes_ready = false;
        if a.local_probe.is_none() && a.local_record.is_none() {
            let entries = returns::entries(a.grants[&plan.local].clone(), true).unwrap();
            a.local_probe = Some(returns::Probe::new(entries));
        }
        a.routed.retain(|row, peer| peers.get(row) == Some(peer));
        for (&row, grant) in &a.grants {
            if row == plan.local {
                continue;
            }
            let Some(&peer) = peers.get(&row) else {
                continue;
            };
            if a.routed.insert(row, peer) == Some(peer) {
                continue;
            }
            a.checked.remove(&row);
            let private_first = transport.client_addr(peer).is_some_and(handoff::private);
            self.outbox.push((
                peer,
                HostMsg::Handoff(Response::Grant {
                    grant: grant.clone(),
                    private_first,
                }),
            ));
            if a.assigned {
                let msg = a.assignment(&plan.members, plan.local);
                self.outbox.push((peer, HostMsg::Handoff(msg)));
            }
        }
        if let Some((record, reachable)) = a.local_probe.as_mut().and_then(returns::Probe::poll) {
            a.local_saved = record.save().is_ok();
            a.checked.insert(plan.local, reachable);
            a.local_probe = None;
            a.local_record = Some(record);
        }
        if !a.checked.contains_key(&plan.local) {
            return;
        }
        let mut missing = false;
        for member in &plan.members {
            if member.row == plan.local
                || member.row == a.attempt.candidate
                || member.side == SIDE_OBSERVER
                || !peers.contains_key(&member.row)
                || self.world.victory(member.side) != sim::Victory::None
            {
                continue;
            }
            match a.checked.get(&member.row) {
                Some(true) => {}
                Some(false) => {
                    let peer = peers[&member.row];
                    self.cancel_handoff();
                    self.tell(
                        peer,
                        Response::Notice("Маршрут к преемнику недоступен".into()),
                    );
                    return;
                }
                None => missing = true,
            }
        }
        a.routes_ready = !missing;
        if missing && a.assigned {
            a.waiting_since.get_or_insert_with(Instant::now);
        } else {
            a.waiting_since = None;
        }
        if missing || a.assigned {
            return;
        }
        a.assigned = true;
        let a = plan.active.as_ref().unwrap();
        let msg = a.assignment(&plan.members, plan.local);
        if let Some(&peer) = peers.get(&plan.local) {
            self.outbox
                .push((peer, HostMsg::Handoff(a.local_notice(plan))));
        }
        self.notify(msg);
    }

    fn can_transfer(&self) -> bool {
        let Some(plan) = &self.handoff else {
            return false;
        };
        let local = plan.member(plan.local).side;
        !self.world.match_over()
            && self
                .migration
                .is_some_and(|(_, max)| max == 0 || self.world.tick < max)
            && (local == SIDE_OBSERVER || self.world.victory(local) == sim::Victory::None)
            && !self
                .pending
                .iter()
                .any(|cmd| matches!(cmd, Command::Surrender { owner } if *owner == local))
    }

    /// The caller has stopped stepping. Once committed, this branch is final
    /// even when the last acknowledgement is lost.
    pub fn transfer_on_exit(&mut self, transport: &mut UdpServerTransport) -> bool {
        if transport.connected_guests(self).next().is_none() || !self.can_transfer() {
            self.cancel_handoff();
            return false;
        }
        let Some(a) = self.handoff.as_mut().and_then(|p| p.active.as_mut()) else {
            return false;
        };
        a.phase = Phase::Stopping;
        let attempt = a.attempt;
        self.notify(Response::Stop(attempt));
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            for event in transport.poll() {
                match event {
                    TransportEvent::Disconnected(peer) => self.on_disconnect(peer),
                    TransportEvent::Message(peer, bytes) => {
                        if let Ok(
                            msg @ (ClientMsg::Handoff(_)
                            | ClientMsg::ReplayRequest { .. }
                            | ClientMsg::ReplayAck { .. }
                            | ClientMsg::SnapshotAck { .. }
                            | ClientMsg::Resync
                            | ClientMsg::Bye
                            | ClientMsg::Commands { .. }),
                        ) = ClientMsg::decode(&bytes)
                        {
                            if matches!(msg, ClientMsg::Commands { .. }) {
                                let accepting = self
                                    .handoff
                                    .as_ref()
                                    .and_then(|p| p.active.as_ref())
                                    .is_some_and(|a| {
                                        a.phase == Phase::Stopping && !a.stopped.contains(&peer)
                                    });
                                if !accepting {
                                    self.tell(
                                        peer,
                                        Response::Notice("Приказ отклонён: ввод остановлен".into()),
                                    );
                                    continue;
                                }
                            }
                            self.on_msg(peer, msg);
                        }
                    }
                    _ => {}
                }
            }
            self.poll_handoff(transport);
            let Some(a) = self.handoff.as_mut().and_then(|p| p.active.as_mut()) else {
                break;
            };
            let stopped = self.peers.iter().all(|(&peer, p)| {
                !p.welcomed
                    || p.side == SIDE_OBSERVER
                    || Some(peer) == self.local_peer
                    || a.stopped.contains(&peer)
            });
            if a.phase == Phase::Stopping && stopped && a.assigned && a.ready && a.routes_ready {
                if !self.pending.is_empty() {
                    self.step_once();
                    if !self.can_transfer() {
                        break;
                    }
                }
                let a = self.handoff.as_mut().unwrap().active.as_mut().unwrap();
                let tick = self.world.tick;
                let hash = state_hash(&self.world);
                a.phase = Phase::Frozen(tick, hash);
                self.outbox.push((
                    a.peer,
                    HostMsg::Handoff(Response::Freeze {
                        attempt: a.attempt,
                        tick,
                        hash,
                    }),
                ));
            }
            let a = self.handoff.as_ref().unwrap().active.as_ref().unwrap();
            let received = a.phase == Phase::Committed
                && a.received.contains(&a.peer)
                && self.peers.iter().all(|(&id, p)| {
                    !p.welcomed
                        || p.side == SIDE_OBSERVER
                        || Some(id) == self.local_peer
                        || a.received.contains(&id)
                });
            for (peer, msg) in self.drain_udp(transport) {
                if let Ok(bytes) = msg.encode() {
                    transport.send(peer, bytes);
                }
            }
            transport.flush();
            if received {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if self
            .handoff
            .as_ref()
            .and_then(|p| p.active.as_ref())
            .is_some_and(|a| a.phase == Phase::Committed)
        {
            transport.disconnect_all();
            return true;
        }
        if !self.pending.is_empty() {
            self.step_once();
        }
        self.cancel_handoff();
        let reason = if Instant::now() >= deadline {
            "Передача матча не подтверждена за 8 секунд"
        } else {
            "Нет готового преемника"
        };
        self.notify(Response::Notice(reason.into()));
        for (peer, msg) in self.drain_udp(transport) {
            if let Ok(bytes) = msg.encode() {
                transport.send(peer, bytes);
            }
        }
        transport.flush();
        false
    }

    pub fn finish_handoff(&mut self) {
        self.cancel_handoff();
    }

    pub fn take_match_return(&mut self) -> Option<MatchReturn> {
        let active = self.handoff.as_mut()?.active.as_mut()?;
        if active.phase == Phase::Committed {
            active.local_record.take()
        } else {
            None
        }
    }
}
