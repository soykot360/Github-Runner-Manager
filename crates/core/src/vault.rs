//! Authenticated encryption primitives, not persistent storage.
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use anyhow::{Result, anyhow, bail};

const NONCE: usize = 12;
const TAG: usize = 16;

fn aead(key: &[u8]) -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("AES-256 requires a 32-byte key"))
}

pub fn seal(key: &[u8], plaintext: &[u8], context: &[u8]) -> Result<Vec<u8>> {
    let aead = aead(key)?;
    let mut nonce = [0u8; NONCE];
    getrandom::fill(&mut nonce)?;
    let sealed = aead
        .encrypt(&Nonce::from(nonce), Payload { msg: plaintext, aad: context })
        .map_err(|_| anyhow!("could not encrypt the record"))?;
    Ok([&nonce[..], &sealed].concat())
}

pub fn open(key: &[u8], ciphertext: &[u8], context: &[u8]) -> Result<Vec<u8>> {
    let aead = aead(key)?;
    let Some((nonce, sealed)) = ciphertext.split_first_chunk::<NONCE>().filter(|(_, s)| s.len() >= TAG) else {
        bail!("invalid encrypted record");
    };
    aead.decrypt(&Nonce::from(*nonce), Payload { msg: sealed, aad: context })
        .map_err(|_| anyhow!("cipher: message authentication failed"))
}

/// Bounds a backup passphrase.
pub fn check_passphrase(value: &[u8]) -> Result<()> {
    if !(14..=1024).contains(&value.len()) {
        bail!("backup passphrase must be between 14 and 1024 bytes");
    }
    Ok(())
}

/// Derives a 32-byte backup key with Argon2id.
pub fn passphrase_key(passphrase: &[u8], salt: &[u8]) -> Result<[u8; 32]> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let params = Params::new(64 * 1024, 3, 2, Some(32)).map_err(|e| anyhow!("Argon2 parameters: {e}"))?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase, salt, &mut key)
        .map_err(|e| anyhow!("derive backup key: {e}"))?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn opens_a_record_sealed_by_the_go_version() {
        let derived = passphrase_key(b"throwaway passphrase", b"0123456789abcdef").unwrap();
        assert_eq!(STANDARD.encode(derived), "XkpL0t1u7/4xnYTF26Cjck5I9YWWRFZsZYZIBcQG3Zw=");
        let record = STANDARD.decode("WIUcIM3lr8NdQNr30eH4K3S0nkGpNX+cB7Pb1gcE/fUn4efzmwx/dqA=").unwrap();
        assert_eq!(open(&derived, &record, b"context").unwrap(), b"hello from go");
    }

    #[test]
    fn rejects_changed_records_context_and_keys() {
        let key = [7u8; 32];
        let sealed = seal(&key, b"secret", b"a").unwrap();
        assert_eq!(open(&key, &sealed, b"a").unwrap(), b"secret");
        assert_ne!(sealed, seal(&key, b"secret", b"a").unwrap());
        assert!(open(&key, &sealed, b"b").is_err());
        assert!(open(&[8u8; 32], &sealed, b"a").is_err());
        assert!(open(&key[..31], &sealed, b"a").is_err());
        assert!(open(&key, &sealed[..27], b"a").is_err());
        for i in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[i] ^= 1;
            assert!(open(&key, &changed, b"a").is_err());
        }
    }

    #[test]
    fn bounds_the_passphrase() {
        assert!(check_passphrase(&[b'x'; 13]).is_err());
        assert!(check_passphrase(&[b'x'; 14]).is_ok());
        assert!(check_passphrase(&[b'x'; 1024]).is_ok());
        assert!(check_passphrase(&[b'x'; 1025]).is_err());
    }
}
