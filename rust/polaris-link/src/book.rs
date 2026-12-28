//! What is kept on disk, in a folder of its own only the user can read: this computer's key, the
//! devices it was paired with, whether it lets them in, its relay and its push service.

use crate::push::{Service, Token};
use crate::relay::Relay;
use crate::wire::Level;
use anyhow::{Context, Result};
use iroh::SecretKey;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where a host listens unless told otherwise.
const PORT: u16 = 47811;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Its public key.
    pub id: String,
    pub name: String,
    pub level: Level,
    pub paired_at: u64,
    pub last_seen: u64,
    /// Where notifications reach it, if it wants them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<Phone>,
}

/// The app on a phone, as Apple knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phone {
    pub token: Token,
    /// Xcode put it there: see [`Notice`](crate::push::Notice).
    pub sandbox: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    enabled: bool,
    /// The same each time, so that devices find the computer again.
    port: u16,
    devices: Vec<Device>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relay: Option<Relay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    push: Option<Service>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { enabled: false, port: PORT, devices: vec![], relay: None, push: None }
    }
}

pub struct Book {
    dir: PathBuf,
    kept: Kept,
}

impl Book {
    /// Reads what is kept in `dir`. Nothing there yet: nobody is paired, and nobody is let in.
    pub fn open(dir: &Path) -> Result<Book> {
        let file = dir.join("devices.json");
        let kept = match std::fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} cannot be read", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Kept::default(),
            Err(e) => return Err(e).with_context(|| format!("{} cannot be read", file.display())),
        };
        Ok(Book { dir: dir.to_owned(), kept })
    }

    pub fn enabled(&self) -> bool {
        self.kept.enabled
    }

    pub fn set_enabled(&mut self, on: bool) -> Result<()> {
        self.change(|k| k.enabled = on)
    }

    pub fn port(&self) -> u16 {
        self.kept.port
    }

    /// The relay devices come in through where they cannot do so directly.
    pub fn relay(&self) -> Option<&Relay> {
        self.kept.relay.as_ref()
    }

    pub fn set_relay(&mut self, relay: Option<Relay>) -> Result<()> {
        self.change(|k| k.relay = relay)
    }

    /// The service that has notifications shown on phones.
    pub fn push(&self) -> Option<&Service> {
        self.kept.push.as_ref()
    }

    pub(crate) fn set_push(&mut self, service: Option<Service>) -> Result<()> {
        self.change(|k| k.push = service)
    }

    pub fn devices(&self) -> &[Device] {
        &self.kept.devices
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.kept.devices.iter().find(|d| d.id == id)
    }

    /// Adds a device, in place of what was known of it.
    pub(crate) fn add(&mut self, device: Device) -> Result<()> {
        self.change(|k| {
            k.devices.retain(|d| d.id != device.id);
            k.devices.push(device);
        })
    }

    pub(crate) fn remove(&mut self, id: &str) -> Result<()> {
        self.change(|k| k.devices.retain(|d| d.id != id))
    }

    pub(crate) fn edit(&mut self, id: &str, change: impl FnOnce(&mut Device)) -> Result<()> {
        self.change(|k| {
            if let Some(d) = k.devices.iter_mut().find(|d| d.id == id) {
                change(d);
            }
        })
    }

    /// What could not be saved is not so in memory either.
    fn change(&mut self, change: impl FnOnce(&mut Kept)) -> Result<()> {
        let mut new = self.kept.clone();
        change(&mut new);
        if new != self.kept {
            save(&self.dir, "devices.json", &serde_json::to_vec_pretty(&new)?)?;
            self.kept = new;
        }
        Ok(())
    }
}

/// What a computer or a device is known by. Who has it can pass for its owner.
#[derive(Clone)]
pub struct Key(pub(crate) SecretKey);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key")
    }
}

impl Key {
    pub fn generate() -> Key {
        Key(SecretKey::generate())
    }

    /// For a device with a safe place of its own for keys, such as a phone's keychain.
    pub fn from_bytes(bytes: &[u8]) -> Result<Key> {
        Ok(Key(SecretKey::from_bytes(bytes.try_into().ok().context("That is not a key.")?)))
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    /// The key kept in a folder, made the first time.
    pub fn in_folder(dir: &Path) -> Result<Key> {
        let file = dir.join("key");
        match std::fs::read(&file) {
            Ok(b) => Key::from_bytes(&b).with_context(|| format!("{} is damaged", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = Key::generate();
                save(dir, "key", &key.to_bytes())?;
                Ok(key)
            }
            Err(e) => Err(e).with_context(|| format!("{} cannot be read", file.display())),
        }
    }
}

/// Writes a file only the user can read, whole or not at all.
fn save(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let new = dir.join(format!("{name}.tmp"));
    let write = || -> std::io::Result<()> {
        #[allow(unused_mut)]
        let mut folder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.recursive(true).create(dir)?;
        let _ = std::fs::remove_file(&new);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut f = options.open(&new)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&new, dir.join(name))
    };
    write().with_context(|| format!("{} cannot be saved", dir.join(name).display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_stays_the_same_and_a_damaged_one_is_not_replaced() {
        let dir = std::env::temp_dir().join(format!("polaris-link-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!Book::open(&dir).unwrap().enabled() && !dir.exists(), "looking makes nothing");
        let key = Key::in_folder(&dir).unwrap();
        assert_eq!(Key::in_folder(&dir).unwrap().to_bytes(), key.to_bytes());
        assert_eq!(Key::from_bytes(&key.to_bytes()).unwrap().to_bytes(), key.to_bytes());
        assert_eq!(format!("{key:?}"), "Key", "it does not get into a log");
        std::fs::write(dir.join("key"), "short").unwrap();
        assert!(Key::in_folder(&dir).is_err());
        assert_eq!(std::fs::read(dir.join("key")).unwrap(), b"short");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_relay_is_kept_with_the_devices() {
        let dir = std::env::temp_dir().join(format!("polaris-link-relay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let relay = Relay::new("https://relay.example.com", "s3cret").unwrap();
        let kept = || std::fs::read_to_string(dir.join("devices.json")).unwrap();
        let mut book = Book::open(&dir).unwrap();
        book.set_enabled(true).unwrap();
        assert!(!kept().contains("relay"), "without one the file is as it was before there were relays");
        book.set_relay(Some(relay.clone())).unwrap();
        assert_eq!(Book::open(&dir).unwrap().relay(), Some(&relay));
        book.set_relay(None).unwrap();
        assert!(!kept().contains("s3cret") && Book::open(&dir).unwrap().enabled());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
