use crate::{fail, Result};
#[cfg(any(feature = "desktop", test))]
use ::nostr::ToBech32;
use ::nostr::{nips::nip06::FromMnemonic, FromBech32, Keys, SecretKey};
#[cfg(any(feature = "desktop", test))]
use std::{io::Write, path::Path};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

#[cfg(all(windows, any(feature = "desktop", test)))]
mod windows;

pub(crate) fn import(secret: &str, passphrase: &str) -> Result<Keys> {
    let secret = secret.trim();
    if secret.starts_with("nsec1") && !secret.contains(char::is_whitespace) {
        if !passphrase.is_empty() {
            return Err(fail(
                "A passphrase is only valid with a 24-word BIP39 phrase",
            ));
        }
        return SecretKey::from_bech32(secret)
            .map(Keys::new)
            .map_err(|_| fail("Invalid nsec secret key"));
    }
    if secret.split_whitespace().count() != 24 {
        return Err(fail("Enter an nsec or exactly 24 BIP39 words, not an npub"));
    }
    let phrase = Zeroizing::new(secret.split_whitespace().collect::<Vec<_>>().join(" "));
    bip39::Mnemonic::parse(&*phrase).map_err(|_| fail("Invalid BIP39 words or checksum"))?;
    let passphrase = Zeroizing::new(passphrase.nfkd().collect::<String>());
    Keys::from_mnemonic(&*phrase, Some(&*passphrase)).map_err(|_| fail("Cannot derive NIP-06 key"))
}

pub(crate) trait Vault: Send {
    fn put(&self, keys: &Keys) -> Result<()>;
    fn get(&self, public_key: &str) -> Result<Keys>;
}
pub(crate) struct Keyring;
impl Vault for Keyring {
    fn put(&self, keys: &Keys) -> Result<()> {
        let public = keys.public_key().to_hex();
        let entry = keyring::Entry::new("ScreenEstate.Client", &public)
            .map_err(|_| fail("OS key store unavailable; identity was not saved"))?;
        let secret = Zeroizing::new(keys.secret_key().to_secret_hex());
        entry
            .set_password(&secret)
            .map_err(|_| fail("OS key store refused the secret; identity was not saved"))?;
        let restored = self.get(&public)?;
        if restored.public_key() != keys.public_key() {
            return Err(fail("OS key store verification failed"));
        }
        Ok(())
    }
    fn get(&self, public_key: &str) -> Result<Keys> {
        let entry = keyring::Entry::new("ScreenEstate.Client", public_key)
            .map_err(|_| fail("OS key store unavailable"))?;
        let secret = Zeroizing::new(entry.get_password()
            .map_err(|_| fail("Existing key is missing or OS key store is locked/unavailable; no replacement was generated"))?);
        let keys = Keys::new(
            SecretKey::from_hex(&secret)
                .map_err(|_| fail("OS key store contains an invalid key"))?,
        );
        if keys.public_key().to_hex() != public_key {
            return Err(fail("OS key store does not match the selected identity key"));
        }
        Ok(keys)
    }
}

#[cfg(any(feature = "desktop", test))]
pub(crate) fn export(keys: &Keys, target: &Path) -> Result<()> {
    let parent = target
        .parent()
        .filter(|p| p.is_dir())
        .ok_or_else(|| fail("Choose an existing folder for the key export"))?;
    if target
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(fail("Key export cannot replace a symbolic link"));
    }
    #[cfg(windows)]
    let mut file = windows::private_tempfile(parent)?;
    #[cfg(not(windows))]
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(any(unix, windows)))]
    return Err(fail(
        "Secure private key export is unavailable on this platform",
    ));
    let nsec = Zeroizing::new(
        keys.secret_key()
            .to_bech32()
            .map_err(|_| fail("Cannot encode key export"))?,
    );
    let npub = keys
        .public_key()
        .to_bech32()
        .map_err(|_| fail("Cannot encode public key"))?;
    let text = Zeroizing::new(format!("Screen Estate private key - KEEP PRIVATE\n\n{}\n{npub}\n\nThis private key is NOT covered by CC0. Anyone with it controls this identity.\n", *nsec));
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(target)
        .map_err(|_| fail("Atomic key export failed"))?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_inputs_and_nsec_roundtrip() {
        let keys = Keys::new(
            SecretKey::from_hex("0000000000000000000000000000000000000000000000000000000000000001")
                .unwrap(),
        );
        assert_eq!(
            keys.public_key().to_hex(),
            "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798"
        );
        let nsec = keys.secret_key().to_bech32().unwrap();
        assert_eq!(import(&nsec, "").unwrap().public_key(), keys.public_key());
        for value in [
            keys.public_key().to_bech32().unwrap(),
            "abandon ".repeat(12),
            "abandon ".repeat(24),
            keys.secret_key().to_secret_hex(),
        ] {
            assert!(import(&value, "").is_err());
        }
        assert!(import(&nsec, "extra").is_err());
    }
    #[test]
    fn bip39_24_words_nip06_and_passphrase() {
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
        let keys = import(phrase, "").unwrap();
        assert_ne!(
            keys.public_key(),
            import(phrase, "TREZOR").unwrap().public_key()
        );
        let vector = "equal dragon fabric refuse stable cherry smoke allow alley easy never medal attend together lumber movie what sad siege weather matrix buffalo state shoot";
        assert_eq!(
            import(vector, "").unwrap().secret_key().to_secret_hex(),
            "06992419a8fe821dd8de03d4c300614e8feefb5ea936b76f89976dcace8aebee"
        );
    }
    #[test]
    fn export_is_private_atomic_plaintext_and_not_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.txt");
        let keys = Keys::generate();
        export(&keys, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&keys.secret_key().to_bech32().unwrap()));
        assert!(text.contains(&keys.public_key().to_bech32().unwrap()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    #[cfg(unix)]
    #[test]
    fn export_refuses_symlinks_without_touching_the_previous_copy() {
        let dir = tempfile::tempdir().unwrap();
        let previous = dir.path().join("previous.txt");
        let link = dir.path().join("key.txt");
        std::fs::write(&previous, b"previous private backup").unwrap();
        std::os::unix::fs::symlink(&previous, &link).unwrap();
        assert!(export(&Keys::generate(), &link).is_err());
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(previous).unwrap(), b"previous private backup");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
    #[cfg(unix)]
    #[test]
    fn atomic_export_replaces_the_name_without_truncating_the_previous_open_copy() {
        use std::{io::Read, os::unix::fs::PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.txt");
        std::fs::write(&path, b"previous private backup").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut previous = std::fs::File::open(&path).unwrap();
        let keys = Keys::generate();
        export(&keys, &path).unwrap();
        let mut old = String::new();
        previous.read_to_string(&mut old).unwrap();
        assert_eq!(old, "previous private backup");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&keys.secret_key().to_bech32().unwrap()));
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[cfg(windows)]
    #[test]
    fn open_windows_destination_preserves_previous_data_until_closed() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.txt");
        std::fs::write(&path, b"previous private backup").unwrap();
        let mut previous = std::fs::File::open(&path).unwrap();
        let keys = Keys::generate();
        // Windows MoveFileExW cannot replace an open destination, even with delete sharing.
        assert!(export(&keys, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"previous private backup");
        let mut old = String::new();
        previous.read_to_string(&mut old).unwrap();
        assert_eq!(old, "previous private backup");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        drop(previous);
        export(&keys, &path).unwrap();
        assert!(std::fs::read_to_string(path)
            .unwrap()
            .contains(&keys.secret_key().to_bech32().unwrap()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[test]
    fn failed_atomic_replace_preserves_previous_data_and_removes_temporary_export() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("key.txt");
        std::fs::create_dir(&target).unwrap();
        let previous = target.join("previous.txt");
        std::fs::write(&previous, b"previous private backup").unwrap();
        assert!(export(&Keys::generate(), &target).is_err());
        assert_eq!(std::fs::read(previous).unwrap(), b"previous private backup");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
