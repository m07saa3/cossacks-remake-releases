use super::*;

#[cfg(windows)]
fn path(invitation: &Invitation, name: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(invitation.address.to_string());
    hash.update([0]);
    hash.update(name);
    invitation
        .spent
        .join(format!("room-{:x}.bin", hash.finalize()))
}

#[cfg(windows)]
pub(super) fn prepare(room: Id, name: &str, code: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut plain = Zeroizing::new(room.to_vec());
    plain.extend_from_slice(name.as_bytes());
    plain.push(0);
    plain.extend_from_slice(code);
    dpapi(&plain, true)
}

#[cfg(windows)]
pub(super) fn save(invitation: &Invitation, guest: &Guest, sealed: &[u8]) -> io::Result<()> {
    use std::io::Write;
    fs::create_dir_all(&invitation.spent)?;
    // Publish the code only after recording the tickets claimed in memory.
    let base = guest.code.as_ref().ok_or_else(invalid)?.base;
    for index in 0..TICKETS {
        if guest.used & (1 << index) != 0 {
            invitation.create_marker(base + index as u64)?;
        }
    }
    let target = path(invitation, &guest.name);
    let tmp = target.with_extension(format!("{:016x}.tmp", fresh_client_id()));
    let mut file = File::create_new(&tmp)?;
    let written = file.write_all(sealed).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&tmp, target));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(windows)]
pub(super) fn load(invitation: &Invitation, room: Id, name: &str) -> Option<codes::Code> {
    let mut sealed = Vec::new();
    File::open(path(invitation, name))
        .ok()?
        .take(4097)
        .read_to_end(&mut sealed)
        .ok()?;
    if sealed.len() > 4096 {
        return None;
    }
    let plain = dpapi(&sealed, false).ok()?;
    let code = plain
        .strip_prefix(room.as_slice())?
        .strip_prefix(name.as_bytes())?
        .strip_prefix(&[0])?;
    let code =
        codes::Code::parse(std::str::from_utf8(code).ok()?, invitation.address.port()).ok()?;
    (code.address() == invitation.address).then_some(code)
}

#[cfg(windows)]
pub(in crate::udp) fn dpapi(input: &[u8], protect: bool) -> io::Result<Zeroizing<Vec<u8>>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    use zeroize::Zeroize;

    let source = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(|_| invalid())?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: DPAPI reads source during the call. The API allocates the result
    // with LocalAlloc; copy, wipe, and free it before returning.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &source,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if output.pbData.is_null() {
            return Err(invalid());
        }
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        LocalFree(output.pbData.cast());
        Ok(copy)
    }
}

#[cfg(not(windows))]
pub(super) fn prepare(_: Id, _: &str, _: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(not(windows))]
pub(super) fn save(_: &Invitation, _: &Guest, _: &[u8]) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(not(windows))]
pub(super) fn load(_: &Invitation, _: Id, _: &str) -> Option<codes::Code> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn dpapi_binds_profile_to_room_name_and_address() {
        let port = 42;
        let dir = std::env::temp_dir().join(format!("c3-dpapi-{}", fresh_client_id()));
        let invitation =
            Invitation::loopback_password(port, "password", "guest", dir.clone()).unwrap();
        let code = codes::Code::new(Authority::loopback(port).primary, 1, unix_now()).unwrap();
        let clear = code.encode();
        let room = [5; 16];
        let sealed = prepare(room, "guest", clear.as_bytes()).unwrap();
        let Source::Password(guest) = &invitation.source else {
            unreachable!();
        };
        let mut guest = guest.lock().unwrap();
        guest.code = Some(code);
        save(&invitation, &guest, &sealed).unwrap();
        drop(guest);
        let file = path(&invitation, "guest");
        let mut sealed = fs::read(&file).unwrap();
        assert!(!sealed
            .windows(clear.len())
            .any(|window| window == clear.as_bytes()));
        assert_eq!(load(&invitation, room, "guest").unwrap().encode(), clear);
        assert!(load(&invitation, [6; 16], "guest").is_none());
        assert!(load(&invitation, room, "other").is_none());
        sealed[0] ^= 1;
        fs::write(file, sealed).unwrap();
        assert!(load(&invitation, room, "guest").is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
