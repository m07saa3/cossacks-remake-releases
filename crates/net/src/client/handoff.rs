use super::*;
use crate::handoff::{self, Attempt, Grant, Member, Request, Response};
use crate::udp::{returns, MatchReturn};
use crate::{MigrationRecovery, Transport, TransportEvent, UdpServerTransport};
use std::sync::Mutex;

struct Reserve {
    host_side: u8,
    members: Vec<Member>,
    grants: Vec<Grant>,
    socket: Mutex<Option<UdpServerTransport>>,
    checked: bool,
    freeze: Option<(u64, u64)>,
    verified: bool,
}

#[derive(Default)]
pub(super) struct State {
    attempt: Option<Attempt>,
    reserve: Option<Reserve>,
    probe: Option<returns::Probe>,
    activation: Option<returns::Probe>,
    reachable: Option<bool>,
    saved: bool,
    candidate: Option<String>,
    remote: bool,
    entry: Option<MatchReturn>,
    assigned: bool,
    committed: bool,
    pub(super) notice: Option<String>,
}

impl State {
    pub(super) fn host_surrendered(&self, world: &sim::World) -> bool {
        self.reserve.as_ref().is_some_and(|r| {
            r.host_side != crate::SIDE_OBSERVER && world.victory(r.host_side) != sim::Victory::None
        })
    }

    fn update_notice(&mut self) {
        let Some(name) = &self.candidate else { return };
        let route = if self.reserve.is_some() {
            if self.remote {
                "UDP доступен прежнему ведущему"
            } else {
                "Вход прежнего ведущего недоступен"
            }
        } else {
            match self.reachable {
                Some(true) => "Маршрут UDP проверен",
                Some(false) => "Маршрут UDP недоступен",
                None => "Проверка маршрута UDP",
            }
        };
        let persistence = if self.entry.is_some() && !self.saved {
            ". Возврат только до закрытия игры"
        } else {
            ""
        };
        self.notice = Some(format!("Преемник: {name}. {route}{persistence}"));
    }
    pub(super) fn can_promote(&self) -> bool {
        self.attempt.is_none() || self.assigned && self.reserve.is_some()
    }

    pub(super) fn install(&self, recovery: &mut MigrationRecovery) -> Result<(), String> {
        let Some(reserve) = &self.reserve else {
            return Ok(());
        };
        if self.host_surrendered(recovery.host.world()) {
            return Err("Ведущий выбыл из матча".into());
        }
        if reserve.freeze.is_some_and(|(tick, hash)| {
            recovery.tick() != tick || sim::snapshot::state_hash(recovery.host.world()) != hash
        }) {
            return Err("Не совпала граница передачи матча".into());
        }
        recovery
            .host
            .install_reserve(reserve.members.clone(), &reserve.grants, recovery.side())?;
        let socket = reserve
            .socket
            .lock()
            .unwrap()
            .take()
            .ok_or("Резерв уже передан")?;
        socket.identify_match(&mut recovery.host);
        recovery.secure = Some(socket);
        Ok(())
    }
}

impl ClientSession {
    #[cfg(test)]
    pub(crate) fn handoff_ready_for_test(&self) -> bool {
        self.handoff.reserve.as_ref().is_some_and(|r| r.checked)
    }
    pub fn migration_notice(&self) -> Option<&str> {
        self.handoff.notice.as_deref()
    }

    pub fn migration_committed(&self) -> bool {
        self.handoff.committed && self.handoff.reserve.is_some()
    }

    pub fn take_redirect(&mut self) -> Option<MatchReturn> {
        if self.handoff.committed {
            let entry = self.handoff.entry.take()?;
            self.retire_return();
            Some(entry)
        } else {
            None
        }
    }

    /// A confirmed successor supersedes only this session's former return right.
    pub fn retire_return(&mut self) {
        if let Some(entry) = self.returned.take() {
            entry.remove();
        }
    }

    pub(super) fn old_host_welcomed(&mut self) {
        self.handoff.activation = None;
        if !self.handoff.committed {
            self.handoff.assigned = false;
        }
    }

    pub(super) fn end_handoff(&mut self) {
        if let Some(entry) = self.handoff.entry.take() {
            entry.remove();
        }
        if self.handoff.attempt.is_some() {
            self.migration.reset_transfer();
        }
        self.handoff = State::default();
    }

    fn send_handoff(&mut self, msg: Request) {
        self.outbox.push(ClientMsg::Handoff(msg));
    }

    pub(super) fn handoff_response(&mut self, response: Response) {
        let Some(session) = self.session else { return };
        match response {
            Response::Current(attempt) if self.handoff.attempt != attempt => self.end_handoff(),
            Response::Offer {
                attempt,
                host_row,
                observed,
                members,
            } if attempt.source == session
                && self.side == Some(attempt.candidate)
                && handoff::valid_roster(&members, attempt.candidate)
                && host_row != attempt.candidate
                && members.iter().any(|m| m.row == host_row)
                && members
                    .iter()
                    .any(|m| m.row == attempt.candidate && m.name == self.name) =>
            {
                self.end_handoff();
                self.handoff.attempt = Some(attempt);
                self.migration.internet_sides = Some(
                    members
                        .iter()
                        .filter(|m| m.side != crate::SIDE_OBSERVER)
                        .map(|m| m.side)
                        .collect(),
                );
                let reserve = returns::reserve(observed).or_else(|e| {
                    if members
                        .iter()
                        .filter(|m| m.side != crate::SIDE_OBSERVER)
                        .count()
                        == 2
                    {
                        UdpServerTransport::internet_loopback(0)
                    } else {
                        Err(e)
                    }
                });
                let Ok(socket) = reserve else {
                    self.send_handoff(Request::Failed(attempt));
                    return;
                };
                let Ok(grants) = returns::grants(&socket, attempt, &members) else {
                    self.send_handoff(Request::Failed(attempt));
                    return;
                };
                self.send_handoff(Request::Reserve {
                    attempt,
                    grants: grants.clone(),
                });
                self.handoff.reserve = Some(Reserve {
                    host_side: members.iter().find(|m| m.row == host_row).unwrap().side,
                    members,
                    grants,
                    socket: Mutex::new(Some(socket)),
                    checked: false,
                    freeze: None,
                    verified: false,
                });
            }
            Response::Grant {
                grant,
                private_first,
            } if grant.attempt.source == session
                && self.side == Some(grant.member.side)
                && self.name == grant.member.name =>
            {
                if self.handoff.attempt != Some(grant.attempt) {
                    self.end_handoff();
                } else if let Some(entry) = self.handoff.entry.take() {
                    entry.remove();
                }
                self.handoff.attempt = Some(grant.attempt);
                self.handoff.reachable = None;
                if let Ok(entries) = returns::entries(grant, private_first) {
                    self.handoff.probe = Some(returns::Probe::new(entries));
                }
            }
            Response::Assigned {
                attempt,
                candidate_name,
                remote,
            } if self.handoff.attempt == Some(attempt) => {
                self.handoff.assigned = true;
                self.handoff.candidate = Some(candidate_name);
                self.handoff.remote = remote;
                self.handoff.update_notice();
            }
            Response::Freeze {
                attempt,
                tick,
                hash,
            } if self.handoff.attempt == Some(attempt) && self.handoff.assigned => {
                if let Some(reserve) = &mut self.handoff.reserve {
                    reserve.freeze = Some((tick, hash));
                }
            }
            Response::Commit(attempt)
                if self.handoff.attempt == Some(attempt) && self.handoff.assigned =>
            {
                if self.handoff.reserve.as_ref().is_some_and(|r| !r.verified) {
                    return;
                }
                self.handoff.committed = true;
                if self.handoff.reserve.is_some() || self.handoff.entry.is_some() {
                    self.send_handoff(Request::Received(attempt));
                }
            }
            Response::Cancel(attempt)
                if self.handoff.attempt == Some(attempt) && !self.handoff.committed =>
            {
                self.end_handoff()
            }
            Response::Notice(text) => self.handoff.notice = Some(text),
            _ => {}
        }
    }

    /// Run on the network thread after processing all incoming events.
    pub fn poll_migration(&mut self) {
        let Some(attempt) = self.handoff.attempt else {
            return;
        };
        if let Some((record, reachable)) =
            self.handoff.probe.as_mut().and_then(returns::Probe::poll)
        {
            let saved = record.save().is_ok();
            self.handoff.saved = saved;
            self.handoff.reachable = Some(reachable);
            self.handoff.entry = Some(record);
            self.handoff.probe = None;
            self.handoff.update_notice();
            self.send_handoff(Request::Checked {
                attempt,
                reachable,
                saved,
            });
            if self.handoff.committed {
                self.send_handoff(Request::Received(attempt));
            }
        }
        if !self.connected
            && self.state == ClientState::Connecting
            && self.handoff.assigned
            && !self.handoff.committed
            && self.handoff.reachable == Some(true)
        {
            if let Some(entry) = self.handoff.entry.clone() {
                let probe = self
                    .handoff
                    .activation
                    .get_or_insert_with(|| returns::Probe::activation(entry));
                if probe.poll().is_some_and(|(_, live)| live) {
                    self.handoff.committed = true;
                    self.handoff.activation = None;
                }
            }
        }
        let Some(reserve) = self.handoff.reserve.as_mut() else {
            return;
        };
        {
            let mut socket = reserve.socket.lock().unwrap();
            let Some(socket) = socket.as_mut() else {
                return;
            };
            for event in socket.poll() {
                if let TransportEvent::Message(peer, bytes) = event {
                    if let Ok(ClientMsg::Handoff(Request::Probe(target))) =
                        ClientMsg::decode(&bytes)
                    {
                        if target == socket.session
                            && reserve.grants.iter().any(|g| {
                                returns::entries(g.clone(), false)
                                    .is_ok_and(|v| v[0].right() == peer >> 8)
                            })
                        {
                            socket.send(
                                peer,
                                HostMsg::Handoff(Response::ProbeOk(target))
                                    .encode()
                                    .unwrap(),
                            );
                        }
                    }
                }
            }
            socket.flush();
        }
        if !self.connected || !self.handoff.assigned || self.handoff.committed {
            return;
        }
        if !reserve.checked && self.migration.ready().is_ok() {
            reserve.checked = true;
            self.outbox
                .push(ClientMsg::Handoff(Request::Ready(attempt)));
        }
        if let Some((tick, hash)) = reserve.freeze.filter(|_| !reserve.verified) {
            if !self.migration.at_boundary(tick) || self.bad_snapshot {
                return;
            }
            if self.migration.prepare(self.world.as_ref()).is_ok_and(|r| {
                r.tick() == tick && sim::snapshot::state_hash(r.host.world()) == hash
            }) {
                self.outbox.push(ClientMsg::Handoff(Request::Verified {
                    attempt,
                    tick,
                    hash,
                }));
                reserve.verified = true;
            }
        }
    }
}
