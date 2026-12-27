//! Private control messages on the existing reliable, authenticated channel.
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub source: u64,
    pub number: u64,
    pub candidate: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub row: u8,
    pub name: String,
    pub side: u8,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub attempt: Attempt,
    pub target: u64,
    pub member: Member,
    pub primary: String,
    pub alternate: Option<String>,
    pub port: u16,
}

impl Drop for Grant {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.primary.zeroize();
        self.alternate.zeroize();
    }
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("attempt", &self.attempt)
            .field("member", &self.member)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Reserve {
        attempt: Attempt,
        grants: Vec<Grant>,
    },
    Failed(Attempt),
    Checked {
        attempt: Attempt,
        reachable: bool,
        saved: bool,
    },
    Probe(u64),
    Ready(Attempt),
    Verified {
        attempt: Attempt,
        tick: u64,
        hash: u64,
    },
    Received(Attempt),
    Stopped(Attempt),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Current(Option<Attempt>),
    Offer {
        attempt: Attempt,
        host_row: u8,
        observed: Ipv4Addr,
        members: Vec<Member>,
    },
    Grant {
        grant: Grant,
        private_first: bool,
    },
    ProbeOk(u64),
    /// Sent by the active host only, never by a waiting reserve.
    Live(u64),
    Assigned {
        attempt: Attempt,
        candidate_name: String,
        remote: bool,
    },
    Cancel(Attempt),
    Freeze {
        attempt: Attempt,
        tick: u64,
        hash: u64,
    },
    Commit(Attempt),
    Notice(String),
    Stop(Attempt),
}

pub(crate) fn valid_roster(members: &[Member], candidate: u8) -> bool {
    let mut sides = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    members.len() <= 11
        && members
            .iter()
            .any(|m| m.row == candidate && m.side != crate::SIDE_OBSERVER)
        && members.iter().all(|m| {
            m.row < 11
                && crate::room::valid_text(&m.name, crate::room::NAME)
                && names.insert(&m.name)
                && (m.side == crate::SIDE_OBSERVER
                    || (m.side == m.row
                        && (m.side as usize) < sim::MAX_PLAYERS
                        && sides.insert(m.side)))
        })
        && members.windows(2).all(|pair| pair[0].row < pair[1].row)
        && (2..=8).contains(&sides.len())
}

pub(crate) fn seat(members: &[Member], attempt: Attempt, row: u8) -> Option<u8> {
    members
        .iter()
        .filter(|m| m.row != attempt.candidate)
        .position(|m| m.row == row)
        .map(|index| index as u8 + 1)
}

pub(crate) fn private(addr: SocketAddr) -> bool {
    matches!(addr.ip(), std::net::IpAddr::V4(ip) if crate::udp::is_private_ipv4(ip))
}
