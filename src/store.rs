use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use chrono::{Local, NaiveDate};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    crypto::{
        VAULT_RELATIVE_PATH, VaultKey, create_vault, read_vault_metadata, unlock_vault,
        write_vault_metadata,
    },
};

const NOTE_SUFFIX: &str = ".md.age";
const IMAGE_SIZES_PATH: &str = "config/image-sizes.json";
const SETTINGS_PATH: &str = "config/settings.json";
const MAX_NOTE_CHARS: usize = 120;
const MAX_ENCODED_NOTE_BYTES: usize = 240;

// A note name becomes one path segment. In particular, slashes and percent
// signs cannot be used to escape the pages directory.
const NOTE_NAME_ENCODE_SET: &AsciiSet = &CONTROLS.add(b'/').add(b'%').add(b'\\');

/// A decrypted note, ready to be displayed or edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub name: String,
    pub content: String,
}

/// Metadata for a note without decrypting its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteMetadata {
    pub name: String,
    pub modified: SystemTime,
}

/// An unlocked notebook rooted at a portable folder.
///
/// The password is used to derive keys and is not retained. The derived keys
/// are zeroized when this value is dropped.
pub struct NoteStore {
    root: PathBuf,
    key: VaultKey,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ImageSizes {
    #[serde(default)]
    notes: BTreeMap<String, BTreeMap<String, u32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_dark_mode")]
    pub dark_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark_mode: default_dark_mode(),
        }
    }
}

const fn default_dark_mode() -> bool {
    true
}

impl NoteStore {
    /// Create a new encrypted notebook and unlock it.
    pub fn create(root: impl AsRef<Path>, password: &str) -> Result<Self> {
        if password.is_empty() {
            return Err(Error::InvalidVault(
                "a non-empty password is required".to_owned(),
            ));
        }
        if root.as_ref().as_os_str().is_empty() {
            return Err(Error::EmptyFolder);
        }
        let root = root.as_ref().to_path_buf();
        let vault_path = root.join(VAULT_RELATIVE_PATH);
        if vault_path.exists() {
            return Err(Error::VaultAlreadyInitialized(root));
        }
        std::fs::create_dir_all(root.join("pages"))
            .and_then(|()| std::fs::create_dir_all(root.join("assets")))
            .and_then(|()| std::fs::create_dir_all(root.join("config")))
            .map_err(|error| Error::io(format!("creating notebook {}", root.display()), error))?;
        let (metadata, key) = create_vault(password)?;
        write_vault_metadata(&vault_path, &metadata)?;
        Ok(Self { root, key })
    }

    /// Unlock an existing notebook with its password.
    pub fn unlock(root: impl AsRef<Path>, password: &str) -> Result<Self> {
        if root.as_ref().as_os_str().is_empty() {
            return Err(Error::EmptyFolder);
        }
        let root = root.as_ref().to_path_buf();
        let metadata = read_vault_metadata(&root.join(VAULT_RELATIVE_PATH))?;
        let key = unlock_vault(&metadata, password)?;
        std::fs::create_dir_all(root.join("pages"))
            .and_then(|()| std::fs::create_dir_all(root.join("assets")))
            .and_then(|()| std::fs::create_dir_all(root.join("config")))
            .map_err(|error| Error::io(format!("opening notebook {}", root.display()), error))?;
        Ok(Self { root, key })
    }

    /// Alias for [`NoteStore::unlock`].
    pub fn open(root: impl AsRef<Path>, password: &str) -> Result<Self> {
        Self::unlock(root, password)
    }

    pub fn is_initialized(root: impl AsRef<Path>) -> bool {
        root.as_ref().join(VAULT_RELATIVE_PATH).is_file()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn pages_dir(&self) -> PathBuf {
        self.root.join("pages")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.root.join("assets")
    }

    /// Create an empty note. Existing notes are never overwritten.
    pub fn create_note(&self, name: &str) -> Result<Note> {
        validate_note_name(name)?;
        let path = self.note_path(name)?;
        if path.exists() {
            return Err(Error::NoteAlreadyExists(name.to_owned()));
        }
        self.write_new_note(name, "")?;
        Ok(Note {
            name: name.to_owned(),
            content: String::new(),
        })
    }

    /// Decrypt and open a note.
    pub fn open_note(&self, name: &str) -> Result<Note> {
        validate_note_name(name)?;
        let path = self.note_path(name)?;
        let encrypted = std::fs::read(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::NoteNotFound(name.to_owned())
            } else {
                Error::io(format!("reading note {}", path.display()), error)
            }
        })?;
        let content = self.key.decrypt_note(name, &encrypted)?;
        Ok(Note {
            name: name.to_owned(),
            content,
        })
    }

    /// Open a note, creating an empty one when its link target does not exist.
    pub fn open_or_create_note(&self, name: &str) -> Result<Note> {
        match self.open_note(name) {
            Ok(note) => Ok(note),
            Err(Error::NoteNotFound(_)) => self.create_note(name),
            Err(error) => Err(error),
        }
    }

    /// Create or replace a note's encrypted contents.
    pub fn save_note(&self, note: &Note) -> Result<()> {
        validate_note_name(&note.name)?;
        let path = self.note_path(&note.name)?;
        let encrypted = self.key.encrypt_note(&note.name, &note.content)?;
        crate::crypto::atomic_write(&path, &encrypted)
    }

    /// Update an existing note, returning an error if it was deleted.
    pub fn update_note(&self, name: &str, content: &str) -> Result<()> {
        validate_note_name(name)?;
        let path = self.note_path(name)?;
        if !path.is_file() {
            return Err(Error::NoteNotFound(name.to_owned()));
        }
        self.save_note(&Note {
            name: name.to_owned(),
            content: content.to_owned(),
        })
    }

    /// Rename a note while preserving its encrypted contents.
    pub fn rename_note(&self, old_name: &str, new_name: &str) -> Result<Note> {
        validate_note_name(old_name)?;
        validate_note_name(new_name)?;
        if old_name == new_name {
            return self.open_note(old_name);
        }
        let old_path = self.note_path(old_name)?;
        let new_path = self.note_path(new_name)?;
        if !old_path.is_file() {
            return Err(Error::NoteNotFound(old_name.to_owned()));
        }
        if new_path.exists() {
            return Err(Error::NoteAlreadyExists(new_name.to_owned()));
        }
        let note = self.open_note(old_name)?;
        let encrypted = self.key.encrypt_note(new_name, &note.content)?;
        crate::crypto::atomic_write(&new_path, &encrypted)?;
        if let Err(error) = std::fs::remove_file(&old_path) {
            let _ = std::fs::remove_file(&new_path);
            return Err(Error::io(format!("renaming note {old_name:?}"), error));
        }
        // The note rename has already succeeded. Image metadata is best-effort
        // and must not make the caller retry a rename that actually happened.
        let _ = self.move_image_sizes(old_name, new_name);
        Ok(Note {
            name: new_name.to_owned(),
            content: note.content,
        })
    }

    pub fn delete_note(&self, name: &str) -> Result<()> {
        validate_note_name(name)?;
        let path = self.note_path(name)?;
        if !path.is_file() {
            return Err(Error::NoteNotFound(name.to_owned()));
        }
        std::fs::remove_file(path)
            .map_err(|error| Error::io(format!("deleting note {name:?}"), error))?;
        let _ = self.remove_image_sizes(name);
        Ok(())
    }

    /// List note names and modification times without decrypting note bodies.
    pub fn list_notes(&self) -> Result<Vec<NoteMetadata>> {
        let directory = self.pages_dir();
        let entries = std::fs::read_dir(&directory)
            .map_err(|error| Error::io(format!("reading {}", directory.display()), error))?;
        let mut notes = Vec::new();
        for entry in entries {
            let entry = entry.map_err(Error::from)?;
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let Some(encoded) = file_name.strip_suffix(NOTE_SUFFIX) else {
                continue;
            };
            let Ok(name) = decode_note_name(encoded) else {
                // Ignore unrelated or temporary files in the pages folder.
                continue;
            };
            if validate_note_name(&name).is_err() {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            notes.push(NoteMetadata { name, modified });
        }
        notes.sort_by_key(|note| note.name.to_lowercase());
        Ok(notes)
    }

    /// Return daily notes ordered from newest to oldest.
    pub fn list_daily_notes(&self) -> Result<Vec<NoteMetadata>> {
        let mut notes = self
            .list_notes()?
            .into_iter()
            .filter(|note| NaiveDate::parse_from_str(&note.name, "%Y-%m-%d").is_ok())
            .collect::<Vec<_>>();
        notes.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(notes)
    }

    pub fn today() -> String {
        Local::now().date_naive().format("%Y-%m-%d").to_string()
    }

    /// Save an attachment and return its notebook-relative Markdown URL.
    pub fn save_asset(&self, suggested_name: &str, bytes: &[u8]) -> Result<String> {
        validate_asset_name(suggested_name)?;
        let suggested = Path::new(suggested_name)
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| Error::InvalidAssetName {
                name: suggested_name.to_owned(),
                reason: "not a file name".to_owned(),
            })?;
        let extension = Path::new(suggested)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| {
                let extension = extension
                    .chars()
                    .filter(|character| character.is_alphanumeric())
                    .take(16)
                    .collect::<String>();
                if extension.is_empty() {
                    String::new()
                } else {
                    format!(".{extension}")
                }
            })
            .unwrap_or_default();
        let stem = Path::new(suggested)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("attachment");
        let mut random = [0_u8; 6];
        OsRng.fill_bytes(&mut random);
        let random = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let file_name = format!("{}-{random}{extension}", sanitize_stem(stem));
        let path = self.assets_dir().join(&file_name);
        crate::crypto::atomic_write(&path, bytes)?;
        Ok(format!("assets/{file_name}"))
    }

    /// Resolve an image or attachment URL inside this notebook.
    pub fn resolve_asset(&self, url: &str) -> Result<PathBuf> {
        let decoded = percent_decode_str(url)
            .decode_utf8()
            .map_err(|_| Error::AssetOutsideNotebook(url.to_owned()))?;
        let decoded = decoded.replace('\\', "/");
        if decoded.starts_with("../") && !decoded.starts_with("../assets/") {
            return Err(Error::AssetOutsideNotebook(url.to_owned()));
        }
        let relative = decoded
            .strip_prefix("../")
            .or_else(|| decoded.strip_prefix("./"))
            .unwrap_or(&decoded);
        let path = Path::new(relative);
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(Error::AssetOutsideNotebook(url.to_owned()));
        }
        let relative = if relative.starts_with("assets/") {
            relative.to_owned()
        } else {
            format!("assets/{relative}")
        };
        let assets_root = self.assets_dir();
        let path = self.root.join(relative);
        if !path.starts_with(&assets_root) {
            return Err(Error::AssetOutsideNotebook(url.to_owned()));
        }
        if path.exists() {
            let canonical_root = assets_root
                .canonicalize()
                .map_err(|error| Error::io("resolving assets directory", error))?;
            let canonical_path = path
                .canonicalize()
                .map_err(|error| Error::io("resolving asset", error))?;
            if !canonical_path.starts_with(canonical_root) {
                return Err(Error::AssetOutsideNotebook(url.to_owned()));
            }
        }
        Ok(path)
    }

    pub fn image_width(&self, note: &str, asset_url: &str) -> Option<u32> {
        let sizes = self.read_image_sizes().ok()?;
        sizes.notes.get(note)?.get(asset_url).copied()
    }

    pub fn set_image_width(&self, note: &str, asset_url: &str, width: u32) -> Result<()> {
        if width == 0 || width > 16_384 {
            return Err(Error::InvalidVault(
                "image width must be between 1 and 16384".to_owned(),
            ));
        }
        let mut sizes = self.read_image_sizes().unwrap_or_default();
        sizes
            .notes
            .entry(note.to_owned())
            .or_default()
            .insert(asset_url.to_owned(), width);
        self.write_image_sizes(&sizes)
    }

    pub fn settings(&self) -> Settings {
        let path = self.root.join(SETTINGS_PATH);
        std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(settings)
            .map_err(|error| Error::InvalidVault(error.to_string()))?;
        crate::crypto::atomic_write(&self.root.join(SETTINGS_PATH), &bytes)
    }

    fn note_path(&self, name: &str) -> Result<PathBuf> {
        validate_note_name(name)?;
        Ok(self
            .pages_dir()
            .join(format!("{}{NOTE_SUFFIX}", encode_note_name(name))))
    }

    fn write_new_note(&self, name: &str, content: &str) -> Result<()> {
        let path = self.note_path(name)?;
        if path.exists() {
            return Err(Error::NoteAlreadyExists(name.to_owned()));
        }
        let encrypted = self.key.encrypt_note(name, content)?;
        crate::crypto::atomic_write(&path, &encrypted)
    }

    fn read_image_sizes(&self) -> Result<ImageSizes> {
        let path = self.root.join(IMAGE_SIZES_PATH);
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| Error::InvalidVault(error.to_string())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ImageSizes::default()),
            Err(error) => Err(Error::from(error)),
        }
    }

    fn write_image_sizes(&self, sizes: &ImageSizes) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(sizes)
            .map_err(|error| Error::InvalidVault(error.to_string()))?;
        crate::crypto::atomic_write(&self.root.join(IMAGE_SIZES_PATH), &bytes)
    }

    fn move_image_sizes(&self, old_name: &str, new_name: &str) -> Result<()> {
        let mut sizes = self.read_image_sizes().unwrap_or_default();
        if let Some(note_sizes) = sizes.notes.remove(old_name) {
            sizes.notes.insert(new_name.to_owned(), note_sizes);
            self.write_image_sizes(&sizes)?;
        }
        Ok(())
    }

    fn remove_image_sizes(&self, name: &str) -> Result<()> {
        let mut sizes = self.read_image_sizes().unwrap_or_default();
        if sizes.notes.remove(name).is_some() {
            self.write_image_sizes(&sizes)?;
        }
        Ok(())
    }
}

/// Validate and normalize a note name without changing its display spelling.
pub fn validate_note_name(name: &str) -> Result<()> {
    let invalid = |reason: &str| Error::InvalidNoteName {
        name: name.to_owned(),
        reason: reason.to_owned(),
    };
    if name.is_empty() {
        return Err(invalid("the name cannot be empty"));
    }
    if name == "." || name == ".." {
        return Err(invalid("reserved path component"));
    }
    if name.chars().any(|character| character.is_control()) {
        return Err(invalid("control characters are not allowed"));
    }
    if name.contains('/') || name.contains('\\') {
        return Err(invalid("path separators are not allowed"));
    }
    if name.chars().count() > MAX_NOTE_CHARS {
        return Err(invalid("the name is too long"));
    }
    if encode_note_name(name).len() + NOTE_SUFFIX.len() > MAX_ENCODED_NOTE_BYTES {
        return Err(invalid("the encoded file name is too long"));
    }
    Ok(())
}

fn encode_note_name(name: &str) -> String {
    utf8_percent_encode(name, NOTE_NAME_ENCODE_SET).to_string()
}

fn decode_note_name(encoded: &str) -> Result<String> {
    let decoded =
        percent_decode_str(encoded)
            .decode_utf8()
            .map_err(|_| Error::InvalidNoteName {
                name: encoded.to_owned(),
                reason: "invalid UTF-8".to_owned(),
            })?;
    let name = decoded.into_owned();
    validate_note_name(&name)?;
    // Reject non-canonical encodings so two names cannot alias one file.
    if encode_note_name(&name) != encoded {
        return Err(Error::InvalidNoteName {
            name,
            reason: "non-canonical file name".to_owned(),
        });
    }
    Ok(name)
}

fn validate_asset_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.chars().any(|character| character.is_control())
        || Path::new(name).file_name().and_then(|name| name.to_str()) != Some(name)
    {
        return Err(Error::InvalidAssetName {
            name: name.to_owned(),
            reason: "expected a plain file name".to_owned(),
        });
    }
    Ok(())
}

fn sanitize_stem(stem: &str) -> String {
    let sanitized = stem
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .take(80)
        .collect::<String>();
    if sanitized.is_empty() {
        "attachment".to_owned()
    } else {
        sanitized
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_names_are_reversible_and_safe() {
        for name in ["simple", "two words", "100% #home", "unicode-λ"] {
            let encoded = encode_note_name(name);
            assert!(!encoded.contains('/'));
            assert_eq!(decode_note_name(&encoded).unwrap(), name);
        }
        assert!(validate_note_name("../escape").is_err());
        assert!(validate_note_name("").is_err());
    }

    #[test]
    fn store_crud_and_daily_notes() {
        let directory = tempfile::tempdir().unwrap();
        let store = NoteStore::create(directory.path(), "password").unwrap();
        let note = store.open_or_create_note("2026-09-25").unwrap();
        assert_eq!(note.content, "");
        store.update_note("2026-09-25", "# Today").unwrap();
        store.create_note("Ideas").unwrap();
        store.update_note("Ideas", "some **ideas**").unwrap();
        assert_eq!(store.open_note("Ideas").unwrap().content, "some **ideas**");
        assert_eq!(store.list_notes().unwrap().len(), 2);
        assert_eq!(store.list_daily_notes().unwrap()[0].name, "2026-09-25");
        let renamed = store.rename_note("Ideas", "New ideas").unwrap();
        assert_eq!(renamed.name, "New ideas");
        assert!(store.open_note("Ideas").is_err());
        assert_eq!(
            store.open_note("New ideas").unwrap().content,
            "some **ideas**"
        );
        store.delete_note("New ideas").unwrap();
        assert!(store.open_note("New ideas").is_err());
    }

    #[test]
    fn wrong_password_does_not_open_store() {
        let directory = tempfile::tempdir().unwrap();
        NoteStore::create(directory.path(), "right").unwrap();
        assert!(matches!(
            NoteStore::unlock(directory.path(), "wrong"),
            Err(Error::WrongPassword)
        ));
    }

    #[test]
    fn assets_stay_inside_notebook() {
        let directory = tempfile::tempdir().unwrap();
        let store = NoteStore::create(directory.path(), "password").unwrap();
        let url = store.save_asset("pic.png", b"not really a png").unwrap();
        assert!(url.starts_with("assets/"));
        assert!(store.resolve_asset(&url).unwrap().is_file());
        let unusual = store.save_asset("odd name%.p%ng", b"bytes").unwrap();
        assert!(!unusual.contains('%') && !unusual.contains(' '));
        assert!(store.resolve_asset(&unusual).unwrap().is_file());
        assert!(store.resolve_asset("../outside").is_err());
        assert!(store.resolve_asset("/etc/passwd").is_err());
    }

    #[test]
    fn empty_password_does_not_create_a_folder() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("new-notebook");
        assert!(NoteStore::create(&root, "").is_err());
        assert!(!root.exists());
        assert!(matches!(
            NoteStore::create("", "password"),
            Err(Error::EmptyFolder)
        ));
    }
}
