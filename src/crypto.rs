use aes_gcm::{
    Aes256Gcm,
    aead::{Aead, KeyInit, Payload},
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{Error, Result};

pub(crate) const VAULT_RELATIVE_PATH: &str = "config/vault.json";
const NOTE_MAGIC: &[u8; 8] = b"SNOTEv1\0";
const NONCE_SIZE: usize = 12;
const KEY_SIZE: usize = 32;
const DERIVED_KEY_SIZE: usize = KEY_SIZE * 2;
const VERIFIER_PLAINTEXT: &[u8] = b"spongenotes vault verifier v1";
const VERIFIER_AAD: &[u8] = b"spongenotes/vault-verifier/v1";
const NOTE_AAD_PREFIX: &[u8] = b"spongenotes/note/v1\0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VaultMetadata {
    pub version: u32,
    pub kdf: KdfMetadata,
    pub salt: String,
    pub verifier_nonce: String,
    pub verifier_ciphertext: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct KdfMetadata {
    pub algorithm: String,
    pub version: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfMetadata {
    fn default() -> Self {
        Self {
            algorithm: "argon2id".to_owned(),
            version: "0x13".to_owned(),
            // 19 MiB and two iterations keep unlocking responsive while still
            // making offline password guessing substantially more expensive.
            m_cost: 19_456,
            t_cost: 2,
            p_cost: 1,
        }
    }
}

#[derive(Zeroize, ZeroizeOnDrop)]
pub(crate) struct VaultKey {
    pub verifier: [u8; KEY_SIZE],
    pub notes: [u8; KEY_SIZE],
}

impl VaultKey {
    fn from_password(password: &str, salt: &[u8], metadata: &KdfMetadata) -> Result<Self> {
        let params = metadata.argon2_params()?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut derived = [0_u8; DERIVED_KEY_SIZE];
        let result = argon2.hash_password_into(password.as_bytes(), salt, &mut derived);
        if result.is_err() {
            derived.zeroize();
            return Err(Error::InvalidVault(
                "Argon2id rejected the stored parameters".to_owned(),
            ));
        }

        let mut verifier = [0_u8; KEY_SIZE];
        let mut notes = [0_u8; KEY_SIZE];
        verifier.copy_from_slice(&derived[..KEY_SIZE]);
        notes.copy_from_slice(&derived[KEY_SIZE..]);
        derived.zeroize();
        Ok(Self { verifier, notes })
    }

    pub fn encrypt_note(&self, name: &str, plaintext: &str) -> Result<Vec<u8>> {
        let (nonce, ciphertext) = seal(&self.notes, plaintext.as_bytes(), &note_aad(name))
            .map_err(|_| Error::Encryption {
                name: name.to_owned(),
            })?;
        let mut output = Vec::with_capacity(NOTE_MAGIC.len() + NONCE_SIZE + ciphertext.len());
        output.extend_from_slice(NOTE_MAGIC);
        output.extend_from_slice(&nonce);
        output.extend_from_slice(&ciphertext);
        Ok(output)
    }

    pub fn decrypt_note(&self, name: &str, encrypted: &[u8]) -> Result<String> {
        let invalid = || Error::Decryption {
            name: name.to_owned(),
        };
        if encrypted.len() < NOTE_MAGIC.len() + NONCE_SIZE + 16
            || &encrypted[..NOTE_MAGIC.len()] != NOTE_MAGIC
        {
            return Err(invalid());
        }
        let nonce_start = NOTE_MAGIC.len();
        let ciphertext_start = nonce_start + NONCE_SIZE;
        let plaintext = open(
            &self.notes,
            &encrypted[nonce_start..ciphertext_start],
            &encrypted[ciphertext_start..],
            &note_aad(name),
        )
        .map_err(|_| invalid())?;
        String::from_utf8(plaintext).map_err(|_| invalid())
    }
}

impl KdfMetadata {
    fn argon2_params(&self) -> Result<Params> {
        if self.algorithm != "argon2id" || self.version != "0x13" {
            return Err(Error::InvalidVault("unsupported password KDF".to_owned()));
        }
        // Do not trust unbounded values in a damaged or malicious metadata
        // file. These limits are well above our defaults and below values that
        // could exhaust the desktop process.
        if !(8..=1_048_576).contains(&self.m_cost)
            || !(1..=16).contains(&self.t_cost)
            || !(1..=16).contains(&self.p_cost)
        {
            return Err(Error::InvalidVault(
                "password KDF parameters are out of range".to_owned(),
            ));
        }
        Params::new(
            self.m_cost,
            self.t_cost,
            self.p_cost,
            Some(DERIVED_KEY_SIZE),
        )
        .map_err(|error| Error::InvalidVault(error.to_string()))
    }
}

pub(crate) fn create_vault(password: &str) -> Result<(VaultMetadata, VaultKey)> {
    if password.is_empty() {
        return Err(Error::InvalidVault(
            "a non-empty password is required".to_owned(),
        ));
    }
    let kdf = KdfMetadata::default();
    let mut salt = [0_u8; 16];
    OsRng.fill_bytes(&mut salt);
    let metadata_salt = BASE64.encode(salt);
    let key = VaultKey::from_password(password, &salt, &kdf)?;
    let (nonce, ciphertext) =
        seal(&key.verifier, VERIFIER_PLAINTEXT, VERIFIER_AAD).map_err(|_| Error::WrongPassword)?;
    let metadata = VaultMetadata {
        version: 1,
        kdf,
        salt: metadata_salt,
        verifier_nonce: BASE64.encode(nonce),
        verifier_ciphertext: BASE64.encode(ciphertext),
    };
    Ok((metadata, key))
}

pub(crate) fn unlock_vault(metadata: &VaultMetadata, password: &str) -> Result<VaultKey> {
    if metadata.version != 1 || password.is_empty() {
        return Err(Error::WrongPassword);
    }
    let salt = BASE64
        .decode(&metadata.salt)
        .map_err(|_| Error::InvalidVault("invalid vault salt".to_owned()))?;
    if salt.len() != 16 {
        return Err(Error::InvalidVault("invalid vault salt length".to_owned()));
    }
    let key = VaultKey::from_password(password, &salt, &metadata.kdf)?;
    let nonce = BASE64
        .decode(&metadata.verifier_nonce)
        .map_err(|_| Error::InvalidVault("invalid verifier nonce".to_owned()))?;
    let ciphertext = BASE64
        .decode(&metadata.verifier_ciphertext)
        .map_err(|_| Error::InvalidVault("invalid verifier ciphertext".to_owned()))?;
    let plaintext =
        open(&key.verifier, &nonce, &ciphertext, VERIFIER_AAD).map_err(|_| Error::WrongPassword)?;
    if plaintext != VERIFIER_PLAINTEXT {
        return Err(Error::WrongPassword);
    }
    Ok(key)
}

pub(crate) fn read_vault_metadata(path: &std::path::Path) -> Result<VaultMetadata> {
    let bytes = std::fs::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::VaultNotInitialized(path.to_path_buf())
        } else {
            Error::io(format!("reading {}", path.display()), error)
        }
    })?;
    let metadata: VaultMetadata =
        serde_json::from_slice(&bytes).map_err(|error| Error::InvalidVault(error.to_string()))?;
    if metadata.version != 1 {
        return Err(Error::InvalidVault(format!(
            "unsupported vault version {}",
            metadata.version
        )));
    }
    // Validate parameters before doing any expensive derivation.
    metadata.kdf.argon2_params()?;
    Ok(metadata)
}

pub(crate) fn write_vault_metadata(path: &std::path::Path, metadata: &VaultMetadata) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| Error::io(format!("creating {}", parent.display()), error))?;
    }
    let json = serde_json::to_vec_pretty(metadata)
        .map_err(|error| Error::InvalidVault(error.to_string()))?;
    atomic_write(path, &json)
}

fn note_aad(name: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(NOTE_AAD_PREFIX.len() + name.len());
    aad.extend_from_slice(NOTE_AAD_PREFIX);
    aad.extend_from_slice(name.as_bytes());
    aad
}

fn seal(key: &[u8; KEY_SIZE], plaintext: &[u8], aad: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| Error::InvalidVault("invalid encryption key".to_owned()))?;
    let mut nonce = [0_u8; NONCE_SIZE];
    OsRng.fill_bytes(&mut nonce);
    let ciphertext = cipher
        .encrypt(
            aes_gcm::Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| Error::InvalidVault("encryption failed".to_owned()))?;
    Ok((nonce.to_vec(), ciphertext))
}

fn open(key: &[u8; KEY_SIZE], nonce: &[u8], ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if nonce.len() != NONCE_SIZE || ciphertext.len() < 16 {
        return Err(Error::WrongPassword);
    }
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| Error::InvalidVault("invalid encryption key".to_owned()))?;
    cipher
        .decrypt(
            aes_gcm::Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| Error::WrongPassword)
}

/// Write bytes beside their destination and rename them into place. The
/// temporary file is encrypted too; no plaintext temporary note is created.
pub(crate) fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;

    let parent = path.parent().ok_or_else(|| {
        Error::io(
            "determining parent directory",
            std::io::Error::other("no parent"),
        )
    })?;
    std::fs::create_dir_all(parent)
        .map_err(|error| Error::io(format!("creating {}", parent.display()), error))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            Error::io(
                "determining file name",
                std::io::Error::other("invalid path"),
            )
        })?;
    let mut random = [0_u8; 8];
    OsRng.fill_bytes(&mut random);
    let temporary = parent.join(format!(
        ".{file_name}.{}.tmp",
        random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ));

    let write_result = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(Error::io(format!("writing {}", path.display()), error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_round_trip_and_wrong_password() {
        let (metadata, key) = create_vault("correct horse battery staple").unwrap();
        assert!(unlock_vault(&metadata, "correct horse battery staple").is_ok());
        assert!(matches!(
            unlock_vault(&metadata, "wrong"),
            Err(Error::WrongPassword)
        ));
        let encrypted = key.encrypt_note("A note", "hello **world**").unwrap();
        assert!(!encrypted.windows(5).any(|window| window == b"hello"));
        assert_eq!(
            key.decrypt_note("A note", &encrypted).unwrap(),
            "hello **world**"
        );
        assert!(key.decrypt_note("Other note", &encrypted).is_err());
    }

    #[test]
    fn note_tampering_is_detected() {
        let (_, key) = create_vault("password").unwrap();
        let mut encrypted = key.encrypt_note("note", "contents").unwrap();
        let last = encrypted.len() - 1;
        encrypted[last] ^= 1;
        assert!(key.decrypt_note("note", &encrypted).is_err());
    }
}
