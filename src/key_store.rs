//! Persist the DeepSeek API key (Windows DPAPI encrypted) and user preferences.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::w;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};

fn default_app_mode() -> String {
    "interview".to_string()
}
fn default_profile() -> String {
    "interview".to_string()
}
fn default_silence_ms() -> u64 {
    1000
}
fn default_opacity_pct() -> u8 {
    78
}
fn default_font_size() -> u8 {
    18
}
fn default_reply_length() -> String {
    "normal".to_string()
}
fn default_audio_source() -> String {
    "device_only".to_string()
}
fn default_voice_gate() -> String {
    "normal".to_string()
}
fn default_show_heard() -> bool {
    true
}
fn default_assessment_source() -> String {
    "vision".to_string()
}
fn default_watch_level() -> usize {
    3
}

#[derive(Debug, Clone)]
pub struct UserSettings {
    pub app_mode: String,
    pub api_key: String,
    pub custom_context: String,
    pub profile: String,
    pub silence_ms: u64,
    pub opacity_pct: u8,
    pub font_size: u8,
    pub reply_length: String,
    pub audio_source: String,
    pub mic_device_id: String,
    pub voice_gate: String,
    pub show_heard: bool,
    pub assessment_source: String,
    pub auto_answer: bool,
    pub watch_level: usize,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            app_mode: default_app_mode(),
            api_key: String::new(),
            custom_context: String::new(),
            profile: default_profile(),
            silence_ms: default_silence_ms(),
            opacity_pct: default_opacity_pct(),
            font_size: default_font_size(),
            reply_length: default_reply_length(),
            audio_source: default_audio_source(),
            mic_device_id: String::new(),
            voice_gate: default_voice_gate(),
            show_heard: default_show_heard(),
            assessment_source: default_assessment_source(),
            auto_answer: false,
            watch_level: default_watch_level(),
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct StoredSettings {
    #[serde(default = "default_app_mode")]
    app_mode: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    custom_context: String,
    #[serde(default = "default_profile")]
    profile: String,
    #[serde(default = "default_silence_ms")]
    silence_ms: u64,
    #[serde(default = "default_opacity_pct")]
    opacity_pct: u8,
    #[serde(default = "default_font_size")]
    font_size: u8,
    #[serde(default = "default_reply_length")]
    reply_length: String,
    #[serde(default = "default_audio_source")]
    audio_source: String,
    #[serde(default)]
    mic_device_id: String,
    #[serde(default = "default_voice_gate")]
    voice_gate: String,
    #[serde(default = "default_show_heard")]
    show_heard: bool,
    #[serde(default = "default_assessment_source")]
    assessment_source: String,
    #[serde(default)]
    auto_answer: bool,
    #[serde(default = "default_watch_level")]
    watch_level: usize,
}

#[derive(Deserialize)]
struct ChoiceOverlayKeyFile {
    key: String,
}

struct LocalAllocGuard(*mut u8);
impl Drop for LocalAllocGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.0 as *mut _));
            }
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Voice Overlay")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

fn choice_overlay_config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Choice Overlay").join("settings.json")
}

pub fn protect_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut input = data.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &in_blob,
            w!("Voice Overlay API key"),
            None,
            None,
            None,
            0,
            &mut out_blob,
        )
        .map_err(|e| format!("CryptProtectData failed: {e}"))?;
        let _guard = LocalAllocGuard(out_blob.pbData);
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        Ok(slice.to_vec())
    }
}

pub fn unprotect_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut input = data.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&in_blob, None, None, None, None, 0, &mut out_blob)
            .map_err(|e| format!("CryptUnprotectData failed: {e}"))?;
        let _guard = LocalAllocGuard(out_blob.pbData);
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        Ok(slice.to_vec())
    }
}

fn decrypt_b64_key(b64: &str) -> String {
    let Ok(blob) = STANDARD.decode(b64) else {
        return String::new();
    };
    if blob.is_empty() {
        return String::new();
    }
    let Ok(plain) = unprotect_bytes(&blob) else {
        return String::new();
    };
    String::from_utf8(plain).unwrap_or_default()
}

fn read_choice_overlay_key(path: &Path) -> String {
    let Ok(raw) = fs::read_to_string(path) else {
        return String::new();
    };
    let Ok(parsed) = serde_json::from_str::<ChoiceOverlayKeyFile>(&raw) else {
        return String::new();
    };
    decrypt_b64_key(&parsed.key)
}

pub fn load_settings() -> UserSettings {
    let mut out = UserSettings::default();

    if let Ok(raw) = fs::read_to_string(config_path()) {
        if let Ok(parsed) = serde_json::from_str::<StoredSettings>(&raw) {
            out.app_mode = parsed.app_mode;
            out.api_key = decrypt_b64_key(&parsed.key);
            out.custom_context = parsed.custom_context;
            if !parsed.profile.is_empty() {
                out.profile = parsed.profile;
            }
            if parsed.silence_ms >= 500 && parsed.silence_ms <= 3000 {
                out.silence_ms = parsed.silence_ms;
            }
            if parsed.opacity_pct >= 30 && parsed.opacity_pct <= 98 {
                out.opacity_pct = parsed.opacity_pct;
            }
            if matches!(parsed.font_size, 15 | 18 | 22) {
                out.font_size = parsed.font_size;
            }
            if !parsed.reply_length.is_empty() {
                out.reply_length = parsed.reply_length;
            }
            if !parsed.audio_source.is_empty() {
                out.audio_source = parsed.audio_source;
            }
            out.mic_device_id = parsed.mic_device_id;
            if !parsed.voice_gate.is_empty() {
                out.voice_gate = parsed.voice_gate;
            }
            out.show_heard = parsed.show_heard;
            if !parsed.assessment_source.is_empty() {
                out.assessment_source = parsed.assessment_source;
            }
            out.auto_answer = parsed.auto_answer;
            out.watch_level = parsed.watch_level.min(5);
        }
    }

    if out.api_key.is_empty() {
        out.api_key = read_choice_overlay_key(&choice_overlay_config_path());
    }

    out
}

pub fn save_settings(settings: &UserSettings) -> Result<(), String> {
    let path = config_path();
    let protected_b64 = if settings.api_key.is_empty() {
        String::new()
    } else {
        STANDARD.encode(protect_bytes(settings.api_key.as_bytes())?)
    };

    let payload = StoredSettings {
        app_mode: settings.app_mode.clone(),
        key: protected_b64,
        custom_context: settings.custom_context.clone(),
        profile: settings.profile.clone(),
        silence_ms: settings.silence_ms,
        opacity_pct: settings.opacity_pct,
        font_size: settings.font_size,
        reply_length: settings.reply_length.clone(),
        audio_source: settings.audio_source.clone(),
        mic_device_id: settings.mic_device_id.clone(),
        voice_gate: settings.voice_gate.clone(),
        show_heard: settings.show_heard,
        assessment_source: settings.assessment_source.clone(),
        auto_answer: settings.auto_answer,
        watch_level: settings.watch_level,
    };

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip() {
        let secret = b"sk-test-voice-overlay-dpapi";
        let encrypted = protect_bytes(secret).unwrap();
        assert_ne!(encrypted.as_slice(), secret);
        let decrypted = unprotect_bytes(&encrypted).unwrap();
        assert_eq!(decrypted.as_slice(), secret);
    }
}
