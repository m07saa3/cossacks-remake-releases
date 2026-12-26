//! OPAQUE authenticates a shared password. The only grant is an encrypted
//! personal code. A second login for a name never receives that code again.
use super::*;
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration,
    ClientRegistrationFinishParameters, CredentialFinalization, CredentialRequest,
    CredentialResponse, Ristretto255, ServerLogin, ServerLoginParameters, ServerRegistration,
    ServerSetup, TripleDh,
};
use rand::rngs::OsRng;
use zeroize::Zeroizing;

mod client;
pub(in crate::udp) mod profile;
mod server;
pub(in crate::udp) use client::Login;
pub(in crate::udp) use server::PasswordRoom;

struct Suite;
impl CipherSuite for Suite {
    type OprfCs = Ristretto255;
    type KeyExchange = TripleDh<Ristretto255, sha2::Sha512>;
    type Ksf = argon2::Argon2<'static>;
}

type Id = [u8; 16];
const START: &[u8; 8] = b"C3PWD101";
const CHALLENGE: &[u8; 8] = b"C3PWD102";
const FINISH: &[u8; 8] = b"C3PWD103";
const GRANT: &[u8; 8] = b"C3PWD104";
const HEADER: usize = 24;
const NONCE: usize = 24;
const FULL: &[u8] = b"full";
const RESUME: &[u8] = b"resume";

fn header(kind: &[u8; 8], id: Id) -> Vec<u8> {
    [kind.as_slice(), &id].concat()
}

fn context(room: Id, id: Id) -> Vec<u8> {
    [b"C3PWD1".as_slice(), &room, &id].concat()
}

fn seal(key: &[u8], mut header: Vec<u8>, data: &[u8]) -> io::Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| invalid())?;
    let nonce: [u8; NONCE] = generate_random_bytes();
    let sealed = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: data,
                aad: &header,
            },
        )
        .map_err(|_| invalid())?;
    header.extend_from_slice(&nonce);
    header.extend_from_slice(&sealed);
    Ok(header)
}

fn open(key: &[u8], header: &[u8], sealed: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    let (nonce, encrypted) = sealed.split_at_checked(NONCE).ok_or_else(invalid)?;
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| invalid())?;
    cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: encrypted,
                aad: header,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| invalid())
}

fn validate(password: &str, name: &str) -> io::Result<()> {
    if !crate::room::valid_text(password, 128) || !crate::room::valid_text(name, crate::room::NAME)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Недопустимый пароль или имя",
        ));
    }
    Ok(())
}

pub(super) struct Guest {
    name: String,
    password: Option<Zeroizing<String>>,
    pub(super) code: Option<codes::Code>,
    pending: Option<Zeroizing<Vec<u8>>>,
    pub(super) persisted: bool,
    pub(super) used: u64,
}

impl Invitation {
    /// Start authentication on connect. The password is consumed once and
    /// subsequent transports use only the room-specific personal code.
    pub fn from_password(
        ip: Ipv4Addr,
        password: &str,
        name: &str,
        spent: PathBuf,
    ) -> io::Result<Self> {
        if loopback_only() || !(public(ip) || is_private_ipv4(ip)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Укажите локальный или внешний IPv4",
            ));
        }
        Self::password_at((ip, INTERNET_PORT).into(), password, name, spent)
    }

    fn password_at(
        address: SocketAddr,
        password: &str,
        name: &str,
        spent: PathBuf,
    ) -> io::Result<Self> {
        validate(password, name)?;
        Ok(Self {
            address,
            spent,
            source: Source::Password(Arc::new(Mutex::new(Guest {
                name: name.into(),
                password: Some(Zeroizing::new(password.into())),
                code: None,
                pending: None,
                persisted: false,
                used: 0,
            }))),
        })
    }

    #[cfg(test)]
    pub(crate) fn relay_password(
        address: SocketAddr,
        password: &str,
        name: &str,
        spent: PathBuf,
    ) -> io::Result<Self> {
        assert!(address.ip().is_loopback());
        Self::password_at(address, password, name, spent)
    }

    #[cfg(test)]
    pub(crate) fn loopback_password(
        port: u16,
        password: &str,
        name: &str,
        spent: PathBuf,
    ) -> io::Result<Self> {
        Self::password_at((Ipv4Addr::LOCALHOST, port).into(), password, name, spent)
    }

    pub(crate) fn check_name(&self, name: &str) -> io::Result<()> {
        if let Source::Password(guest) = &self.source {
            if guest.lock().unwrap().name != name {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(in crate::udp) fn needs_login(&self) -> bool {
        matches!(&self.source, Source::Password(guest) if guest.lock().unwrap().code.is_none())
    }

    pub fn password_persisted(&self) -> Option<bool> {
        let Source::Password(guest) = &self.source else {
            return None;
        };
        let guest = guest.lock().unwrap();
        if guest.pending.is_some() {
            return None;
        }
        guest.code.as_ref().map(|_| guest.persisted)
    }

    /// Only the socket admitted to the lobby may replace the profile entry.
    pub(crate) fn confirm_password(&self) {
        let Source::Password(guest) = &self.source else {
            return;
        };
        let mut guest = guest.lock().unwrap();
        if let Some(sealed) = guest.pending.take() {
            guest.persisted = profile::save(self, &guest, &sealed).is_ok();
        }
    }
}
