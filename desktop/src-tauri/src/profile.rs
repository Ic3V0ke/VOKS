use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

pub const CHANGED: &str = "voks-profile-changed";

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    #[default]
    Flac,
    Wav,
}

impl RecordingFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UserPrefs {
    pub theme: Theme,
    pub reduce_motion: bool,
    pub lite_ui: bool,
    pub auto_check_updates: bool,
    pub notifications: bool,
    pub incoming_animation: bool,
    pub incoming_speed: u16,
    pub incoming_monitor: Option<String>,
    pub close_to_tray: bool,
    pub auto_record: bool,
    pub resume_recording: bool,
    pub recording_format: RecordingFormat,
    pub name_recordings: bool,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            reduce_motion: false,
            lite_ui: false,
            auto_check_updates: false,
            notifications: true,
            incoming_animation: true,
            incoming_speed: 100,
            incoming_monitor: None,
            close_to_tray: true,
            auto_record: false,
            resume_recording: false,
            recording_format: RecordingFormat::Flac,
            name_recordings: false,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pin {
    pub id: String,
    pub contact_id: Option<u64>,
    pub name: String,
    pub number: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinRequest {
    contact_id: Option<u64>,
    name: String,
    number: String,
    specific_number: bool,
}

impl PinRequest {
    fn into_pin(self) -> Result<Pin, String> {
        let number = normalized_number(&self.number).ok_or("INVALID_NUMBER")?;
        let id = match self.contact_id {
            Some(id) if self.specific_number => format!("contact:{id}:number:{number}"),
            Some(id) => format!("contact:{id}"),
            None => format!("number:{number}"),
        };
        Ok(Pin {
            id,
            contact_id: self.contact_id,
            name: self.name.trim().chars().take(100).collect(),
            number,
        })
    }
}

pub fn normalized_number(text: &str) -> Option<String> {
    let number: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{00a0}' | '-' | '(' | ')' | '.'))
        .collect();
    let digits = number.strip_prefix('+').unwrap_or(&number);
    ((3..=15).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit()))
        .then_some(number)
}

fn avatar_key(key: &str) -> bool {
    key.strip_prefix("contact:")
        .and_then(|id| id.parse::<u64>().ok())
        .is_some()
        || key
            .strip_prefix("number:")
            .is_some_and(|number| normalized_number(number).as_deref() == Some(number))
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub direction: String,
    pub number: Option<String>,
    pub name: Option<String>,
    pub state: String,
    pub created_at: u64,
    pub connected_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub cause: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileState {
    Writing,
    Ready,
    Partial,
    Failed,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingEntry {
    pub id: Uuid,
    pub call_id: String,
    pub file: PathBuf,
    pub format: RecordingFormat,
    pub started_at: u64,
    pub duration_ms: u64,
    pub state: FileState,
    pub issue: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    version: u16,
    pub revision: u64,
    pub prefs: UserPrefs,
    pub pins: Vec<Pin>,
    pub avatars: BTreeMap<String, Uuid>,
    pub history: Vec<HistoryEntry>,
    pub recordings: Vec<RecordingEntry>,
    pub recording_folder: Option<PathBuf>,
    pub error: Option<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            version: 1,
            revision: 0,
            prefs: UserPrefs::default(),
            pins: Vec::new(),
            avatars: BTreeMap::new(),
            history: Vec::new(),
            recordings: Vec::new(),
            recording_folder: None,
            error: None,
        }
    }
}

pub struct Library {
    directory: PathBuf,
    profile: Mutex<Profile>,
}

impl Library {
    pub fn open(directory: PathBuf) -> Self {
        let profile = match fs::read(directory.join("profile-v1.json")) {
            Ok(data) => serde_json::from_slice::<Profile>(&data)
                .ok()
                .filter(|profile| profile.version == 1)
                .unwrap_or_else(unreadable_profile),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Profile::default(),
            Err(_) => unreadable_profile(),
        };
        Self {
            directory,
            profile: Mutex::new(profile),
        }
    }

    pub fn snapshot(&self) -> Profile {
        self.profile
            .lock()
            .map(|value| value.clone())
            .unwrap_or_else(|_| unreadable_profile())
    }

    pub fn preferences(&self) -> UserPrefs {
        self.profile
            .lock()
            .map(|value| value.prefs.clone())
            .unwrap_or_default()
    }

    pub fn update<R>(
        &self,
        change: impl FnOnce(&mut Profile) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut current = self.profile.lock().map_err(|_| "PROFILE_UNAVAILABLE")?;
        if current.error.is_some() {
            return Err("PROFILE_UNAVAILABLE".into());
        }
        let mut next = current.clone();
        let result = change(&mut next)?;
        next.revision = next.revision.wrapping_add(1);
        fs::create_dir_all(&self.directory).map_err(|_| "PROFILE_WRITE_FAILED")?;
        let file = self.directory.join("profile-v1.json");
        let temporary = self
            .directory
            .join(format!("profile-{}.tmp", Uuid::new_v4()));
        let data = serde_json::to_vec(&next).map_err(|_| "PROFILE_WRITE_FAILED")?;
        let saved = (|| {
            let mut handle = File::options()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            handle.write_all(&data)?;
            handle.sync_all()?;
            drop(handle);
            fs::rename(&temporary, &file)
        })();
        if saved.is_err() {
            let _ = fs::remove_file(temporary);
            return Err("PROFILE_WRITE_FAILED".into());
        }
        *current = next;
        Ok(result)
    }

    pub fn observe(&self, entries: Vec<HistoryEntry>) -> Result<bool, String> {
        if entries.is_empty() {
            return Ok(false);
        }
        let current = self.profile.lock().map_err(|_| "PROFILE_UNAVAILABLE")?;
        let changed = entries
            .iter()
            .any(|entry| current.history.iter().find(|saved| saved.id == entry.id) != Some(entry));
        drop(current);
        if !changed {
            return Ok(false);
        }
        self.update(|profile| {
            for entry in entries {
                if let Some(saved) = profile
                    .history
                    .iter_mut()
                    .find(|saved| saved.id == entry.id)
                {
                    if saved.ended_at.is_none() || entry.ended_at.is_some() {
                        *saved = entry;
                    }
                } else {
                    profile.history.push(entry);
                }
            }
            Ok(())
        })?;
        Ok(true)
    }

    pub fn avatar(&self, id: Uuid) -> Option<PathBuf> {
        let profile = self.profile.lock().ok()?;
        profile
            .avatars
            .values()
            .any(|avatar| *avatar == id)
            .then(|| self.avatar_path(id))
    }

    fn avatar_path(&self, id: Uuid) -> PathBuf {
        self.directory.join("avatars").join(format!("{id}.png"))
    }

    pub fn recording(&self, id: Uuid) -> Option<RecordingEntry> {
        self.profile
            .lock()
            .ok()?
            .recordings
            .iter()
            .find(|recording| recording.id == id)
            .cloned()
    }

    pub fn recording_path(&self, id: Uuid) -> Option<PathBuf> {
        let item = self.recording(id)?;
        (matches!(item.state, FileState::Ready | FileState::Partial) && item.file.is_file())
            .then_some(item.file)
    }

    fn store_avatar(&self, key: String, data: Vec<u8>) -> Result<(), String> {
        if !avatar_key(&key) || !valid_avatar(&data) {
            return Err("INVALID_AVATAR".into());
        }
        let id = Uuid::new_v4();
        let path = self.avatar_path(id);
        fs::create_dir_all(path.parent().unwrap()).map_err(|_| "AVATAR_WRITE_FAILED")?;
        fs::write(&path, data).map_err(|_| "AVATAR_WRITE_FAILED")?;
        match self.update(|profile| Ok(profile.avatars.insert(key, id))) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    let _ = fs::remove_file(self.avatar_path(previous));
                }
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_file(path);
                Err(error)
            }
        }
    }
}

fn valid_avatar(data: &[u8]) -> bool {
    if data.len() > 512 * 1024 {
        return false;
    }
    let decoder = png::Decoder::new(io::Cursor::new(data));
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };
    if reader.info().width != 256 || reader.info().height != 256 {
        return false;
    }
    reader
        .output_buffer_size()
        .filter(|size| *size <= 512 * 1024)
        .is_some_and(|size| reader.next_frame(&mut vec![0; size]).is_ok())
}

fn unreadable_profile() -> Profile {
    Profile {
        error: Some("PROFILE_UNAVAILABLE".into()),
        ..Profile::default()
    }
}

pub fn notify(app: &AppHandle) {
    let _ = app.emit(CHANGED, ());
}

#[tauri::command]
pub fn voks_profile(library: State<'_, Arc<Library>>) -> Profile {
    library.snapshot()
}

#[tauri::command]
pub async fn voks_save_prefs(app: AppHandle, prefs: UserPrefs) -> Result<(), String> {
    if !matches!(prefs.incoming_speed, 50 | 75 | 100 | 125 | 150) {
        return Err("INVALID_INCOMING_SPEED".into());
    }
    change(app, move |library| {
        library.update(|profile| {
            if prefs.auto_record && profile.recording_folder.is_none() {
                return Err("RECORD_FOLDER_REQUIRED".into());
            }
            profile.prefs = prefs;
            Ok(())
        })
    })
    .await
}

#[tauri::command]
pub async fn voks_pin_toggle(app: AppHandle, request: PinRequest) -> Result<(), String> {
    let pin = request.into_pin()?;
    let added = change(app.clone(), move |library| {
        library.update(|profile| {
            if let Some(index) = profile.pins.iter().position(|saved| saved.id == pin.id) {
                profile.pins.remove(index);
                Ok(false)
            } else {
                profile.pins.push(pin);
                Ok(true)
            }
        })
    })
    .await?;
    use crate::sounds::{Event, SoundEngine};
    app.state::<Arc<SoundEngine>>().play(if added { Event::Pin } else { Event::Unpin });
    Ok(())
}

#[tauri::command]
pub async fn voks_pin_remove(app: AppHandle, id: String) -> Result<(), String> {
    let removed = change(app.clone(), move |library| {
        library.update(|profile| {
            let count = profile.pins.len();
            profile.pins.retain(|pin| pin.id != id);
            Ok(profile.pins.len() != count)
        })
    })
    .await?;
    if removed {
        app.state::<Arc<crate::sounds::SoundEngine>>().play(crate::sounds::Event::Unpin);
    }
    Ok(())
}

#[tauri::command]
pub async fn voks_pin_move(app: AppHandle, id: String, index: usize) -> Result<(), String> {
    change(app, move |library| {
        library.update(|profile| {
            let old = profile
                .pins
                .iter()
                .position(|pin| pin.id == id)
                .ok_or("PIN_NOT_FOUND")?;
            let pin = profile.pins.remove(old);
            profile.pins.insert(index.min(profile.pins.len()), pin);
            Ok(())
        })
    })
    .await
}

#[tauri::command]
pub async fn voks_avatar_save(app: AppHandle, key: String, png: Vec<u8>) -> Result<(), String> {
    change(app, move |library| library.store_avatar(key, png)).await
}

#[tauri::command]
pub async fn voks_avatar_remove(app: AppHandle, key: String) -> Result<(), String> {
    change(app, move |library| {
        if let Some(previous) = library.update(|profile| Ok(profile.avatars.remove(&key)))? {
            let _ = fs::remove_file(library.avatar_path(previous));
        }
        Ok(())
    })
    .await
}

pub async fn change<R: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Library) -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    let library = Arc::clone(app.state::<Arc<Library>>().inner());
    let result = crate::blocking(move || work(&library)).await?;
    notify(&app);
    Ok(result)
}

pub fn user_folder(library: &Library, path: &Path) -> bool {
    path.canonicalize().is_ok_and(|directory| {
        directory.is_dir()
            && library
                .snapshot()
                .recording_folder
                .is_some_and(|folder| folder == directory)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_retains_pin_order_and_never_arms_recording_by_default() {
        let directory = std::env::temp_dir().join(format!("voks-profile-test-{}", Uuid::new_v4()));
        let library = Library::open(directory.clone());
        assert!(!library.snapshot().prefs.auto_record);
        let number = "+7 (900) 000-00-01";
        let pin_a = PinRequest {
            contact_id: Some(8),
            name: "One".into(),
            number: number.into(),
            specific_number: true,
        }
        .into_pin()
        .unwrap();
        let pin_b = PinRequest {
            contact_id: Some(9),
            name: "Two".into(),
            number: number.into(),
            specific_number: true,
        }
        .into_pin()
        .unwrap();
        assert_ne!(pin_a.id, pin_b.id);
        library
            .update(|profile| {
                profile.pins.push(pin_a);
                Ok(())
            })
            .unwrap();
        library
            .update(|profile| {
                profile.pins.insert(0, pin_b);
                Ok(())
            })
            .unwrap();
        let persisted = Library::open(directory.clone()).snapshot();
        assert_eq!(
            persisted
                .pins
                .iter()
                .map(|pin| pin.contact_id)
                .collect::<Vec<_>>(),
            vec![Some(9), Some(8)]
        );
        assert!(normalized_number("1; 42").is_none());
        let _ = fs::remove_file(directory.join("profile-v1.json"));
        let _ = fs::remove_dir(directory);
    }
}
