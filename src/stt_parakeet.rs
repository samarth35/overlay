//! Local NVIDIA Parakeet TDT 0.6B v3 INT8 speech-to-text via sherpa-onnx (WebSocket server or offline CLI).

use crate::key_store::app_data_dir;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use reqwest::blocking::Client;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PARAKEET_MODEL_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2";
const SHERPA_LATEST_API: &str =
    "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases/latest";

#[derive(Debug, Clone)]
pub enum ParakeetBackendExe {
    WebSocketServer(PathBuf),
    OfflineCli(PathBuf),
}

#[derive(Debug, Clone)]
pub struct ParakeetPaths {
    pub backend: ParakeetBackendExe,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

pub fn stt_root_dir() -> PathBuf {
    app_data_dir().join("stt")
}

pub fn runtime_dir() -> PathBuf {
    stt_root_dir().join("runtime")
}

pub fn model_dir() -> PathBuf {
    stt_root_dir().join("model")
}

fn find_file_recursive(root: &Path, filename: &str) -> Option<PathBuf> {
    if !root.exists() {
        return None;
    }
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, filename) {
                return Some(found);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case(filename))
            .unwrap_or(false)
        {
            return Some(path);
        }
    }
    None
}

fn find_backend_exe(root: &Path) -> Option<ParakeetBackendExe> {
    if let Some(ws) = find_file_recursive(root, "sherpa-onnx-offline-websocket-server.exe") {
        return Some(ParakeetBackendExe::WebSocketServer(ws));
    }
    if let Some(cli) = find_file_recursive(root, "sherpa-onnx-offline.exe") {
        return Some(ParakeetBackendExe::OfflineCli(cli));
    }
    None
}

fn find_model_file(root: &Path, int8_name: &str, fp32_name: &str) -> Option<PathBuf> {
    find_file_recursive(root, int8_name).or_else(|| find_file_recursive(root, fp32_name))
}

pub fn detect_parakeet_paths() -> Option<ParakeetPaths> {
    let backend = find_backend_exe(&runtime_dir())?;
    let mdir = model_dir();
    let encoder = find_model_file(&mdir, "encoder.int8.onnx", "encoder.onnx")?;
    let decoder = find_model_file(&mdir, "decoder.int8.onnx", "decoder.onnx")?;
    let joiner = find_model_file(&mdir, "joiner.int8.onnx", "joiner.onnx")?;
    let tokens = find_file_recursive(&mdir, "tokens.txt")?;

    Some(ParakeetPaths {
        backend,
        encoder,
        decoder,
        joiner,
        tokens,
    })
}

pub fn diagnose_missing_parakeet_files() -> String {
    let rdir = runtime_dir();
    let mdir = model_dir();
    let mut missing = Vec::new();
    if find_backend_exe(&rdir).is_none() {
        missing.push(format!(
            "sherpa-onnx-offline.exe (checked {})",
            rdir.display()
        ));
    }
    if find_model_file(&mdir, "encoder.int8.onnx", "encoder.onnx").is_none() {
        missing.push("encoder.int8.onnx".to_string());
    }
    if find_model_file(&mdir, "decoder.int8.onnx", "decoder.onnx").is_none() {
        missing.push("decoder.int8.onnx".to_string());
    }
    if find_model_file(&mdir, "joiner.int8.onnx", "joiner.onnx").is_none() {
        missing.push("joiner.int8.onnx".to_string());
    }
    if find_file_recursive(&mdir, "tokens.txt").is_none() {
        missing.push("tokens.txt".to_string());
    }
    if missing.is_empty() {
        "Parakeet files missing after extract.".to_string()
    } else {
        format!("Missing after extract: {}", missing.join(", "))
    }
}

pub fn is_parakeet_installed() -> bool {
    detect_parakeet_paths().is_some()
}

fn select_windows_runtime_url(urls: &[(String, String)]) -> Option<String> {
    let eligible: Vec<&(String, String)> = urls
        .iter()
        .filter(|(n, _)| {
            n.ends_with(".tar.bz2")
                && n.contains("win-x64")
                && !n.contains("debug")
                && !n.contains("relwithdebinfo")
                && !n.contains("-lib.")
                && !n.contains("cuda")
                && !n.contains("directml")
                && !n.contains("dml")
                && !n.contains("jni")
        })
        .collect();

    let pick = eligible
        .iter()
        .find(|(n, _)| {
            n.contains("shared")
                && n.contains("-mt-")
                && n.contains("release")
                && n.contains("no-tts")
        })
        .or_else(|| {
            eligible
                .iter()
                .find(|(n, _)| n.contains("shared") && n.contains("-mt-") && n.contains("release"))
        })
        .or_else(|| {
            eligible.iter().find(|(n, _)| {
                n.contains("shared")
                    && n.contains("-md-")
                    && n.contains("release")
                    && n.contains("no-tts")
            })
        })
        .or_else(|| {
            eligible
                .iter()
                .find(|(n, _)| n.contains("shared") && n.contains("-md-") && n.contains("release"))
        })
        .or_else(|| {
            eligible
                .iter()
                .find(|(n, _)| n.contains("release"))
        })
        .or_else(|| eligible.first());

    pick.map(|(_, url)| url.clone())
}

fn resolve_latest_sherpa_windows_url(client: &Client) -> Result<String, String> {
    let resp = client
        .get(SHERPA_LATEST_API)
        .header("User-Agent", "voice-overlay/0.1")
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| format!("Could not query sherpa-onnx release API: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "GitHub release check failed (HTTP {}).",
            resp.status().as_u16()
        ));
    }

    let json: Value = resp
        .json()
        .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "GitHub release contained no assets.".to_string())?;

    let mut urls: Vec<(String, String)> = Vec::new();
    for asset in assets {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        urls.push((name.to_lowercase(), url.to_string()));
    }

    select_windows_runtime_url(&urls)
        .ok_or_else(|| "No compatible Windows x64 sherpa-onnx release archive found.".to_string())
}

fn download_with_progress<F>(
    client: &Client,
    url: &str,
    dest_file: &Path,
    label: &str,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(String),
{
    if let Some(parent) = dest_file.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating dir: {e}"))?;
    }
    let tmp_file = dest_file.with_extension("part");
    let mut resp = client
        .get(url)
        .header("User-Agent", "voice-overlay/0.1")
        .send()
        .map_err(|e| format!("Download failed for {label}: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Download failed for {label} (HTTP {}).",
            resp.status().as_u16()
        ));
    }

    let total = resp.content_length().unwrap_or(0);
    let mut out = File::create(&tmp_file).map_err(|e| format!("File create error: {e}"))?;
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_report = Instant::now();

    loop {
        let n = resp
            .read(&mut buf)
            .map_err(|e| format!("Network read error for {label}: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("Disk write error for {label}: {e}"))?;
        downloaded += n as u64;

        if last_report.elapsed() >= Duration::from_millis(250) {
            last_report = Instant::now();
            if total > 0 {
                let pct = (downloaded * 100 / total).min(100);
                let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                let mb_total = total as f64 / (1024.0 * 1024.0);
                on_progress(format!(
                    "Downloading {label}: {pct}% ({mb_done:.0}/{mb_total:.0} MB)"
                ));
            } else {
                let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                on_progress(format!("Downloading {label}: {mb_done:.1} MB"));
            }
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);

    let _ = fs::remove_file(dest_file);
    fs::rename(&tmp_file, dest_file).map_err(|e| format!("Rename failed: {e}"))?;
    Ok(())
}

fn extract_tar_bz2(archive: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let output = Command::new("tar.exe")
        .arg("-xjf")
        .arg(archive)
        .arg("-C")
        .arg(dest_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to run tar.exe: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("tar extraction failed: {}", stderr.trim()));
    }
    Ok(())
}

pub fn ensure_parakeet_installed<F>(mut on_progress: F) -> Result<ParakeetPaths, String>
where
    F: FnMut(String),
{
    if let Some(paths) = detect_parakeet_paths() {
        return Ok(paths);
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let root = stt_root_dir();
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;

    if find_backend_exe(&runtime_dir()).is_none() {
        on_progress("Checking latest sherpa-onnx Windows runtime...".to_string());
        let runtime_url = resolve_latest_sherpa_windows_url(&client)?;
        let archive_path = root.join("sherpa-runtime.tar.bz2");
        download_with_progress(
            &client,
            &runtime_url,
            &archive_path,
            "sherpa-onnx runtime",
            &mut on_progress,
        )?;
        on_progress("Extracting sherpa-onnx runtime...".to_string());
        let _ = fs::remove_dir_all(runtime_dir());
        extract_tar_bz2(&archive_path, &runtime_dir())?;
        let _ = fs::remove_file(&archive_path);
    }

    let mdir = model_dir();
    if find_model_file(&mdir, "encoder.int8.onnx", "encoder.onnx").is_none()
        || find_model_file(&mdir, "decoder.int8.onnx", "decoder.onnx").is_none()
        || find_model_file(&mdir, "joiner.int8.onnx", "joiner.onnx").is_none()
        || find_file_recursive(&mdir, "tokens.txt").is_none()
    {
        let archive_path = root.join("parakeet-tdt-0.6b-v3-int8.tar.bz2");
        download_with_progress(
            &client,
            PARAKEET_MODEL_URL,
            &archive_path,
            "Parakeet TDT 0.6B v3 INT8",
            &mut on_progress,
        )?;
        on_progress("Extracting Parakeet TDT v3 model...".to_string());
        let _ = fs::remove_dir_all(&mdir);
        extract_tar_bz2(&archive_path, &mdir)?;
        let _ = fs::remove_file(&archive_path);
    }

    detect_parakeet_paths().ok_or_else(diagnose_missing_parakeet_files)
}

enum ParakeetServerInner {
    WebSocket {
        port: u16,
        child: Child,
    },
    OfflineCli {
        exe: PathBuf,
        encoder: PathBuf,
        decoder: PathBuf,
        joiner: PathBuf,
        tokens: PathBuf,
        threads: usize,
    },
}

pub struct ParakeetServer {
    inner: ParakeetServerInner,
}

impl ParakeetServer {
    pub fn start(paths: &ParakeetPaths) -> Result<Self, String> {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).clamp(2, 4))
            .unwrap_or(2);

        match &paths.backend {
            ParakeetBackendExe::WebSocketServer(server_exe) => {
                let listener = TcpListener::bind("127.0.0.1:0")
                    .map_err(|e| format!("Could not reserve local STT port: {e}"))?;
                let port = listener
                    .local_addr()
                    .map_err(|e| format!("Port query failed: {e}"))?
                    .port();
                drop(listener);

                let mut cmd = Command::new(server_exe);
                if let Some(bin_dir) = server_exe.parent() {
                    let existing_path = std::env::var_os("PATH").unwrap_or_default();
                    let mut joined = bin_dir.as_os_str().to_os_string();
                    joined.push(";");
                    joined.push(existing_path);
                    cmd.env("PATH", joined);
                    cmd.current_dir(bin_dir);
                }

                let mut child = cmd
                    .arg(format!("--port={port}"))
                    .arg(format!("--num-threads={threads}"))
                    .arg(format!("--encoder={}", paths.encoder.display()))
                    .arg(format!("--decoder={}", paths.decoder.display()))
                    .arg(format!("--joiner={}", paths.joiner.display()))
                    .arg(format!("--tokens={}", paths.tokens.display()))
                    .arg("--model-type=nemo_transducer")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| format!("Could not launch sherpa-onnx server: {e}"))?;

                let deadline = Instant::now() + Duration::from_secs(60);
                while Instant::now() < deadline {
                    if let Ok(Some(status)) = child.try_wait() {
                        let mut err_text = String::new();
                        if let Some(mut stderr) = child.stderr.take() {
                            let _ = stderr.read_to_string(&mut err_text);
                        }
                        let detail = err_text
                            .lines()
                            .rev()
                            .take(4)
                            .collect::<Vec<_>>()
                            .join(" ");
                        return Err(format!(
                            "Parakeet STT server exited ({status}): {}",
                            if detail.is_empty() {
                                "unknown startup error"
                            } else {
                                &detail
                            }
                        ));
                    }
                    if TcpStream::connect_timeout(
                        &format!("127.0.0.1:{port}").parse().unwrap(),
                        Duration::from_millis(150),
                    )
                    .is_ok()
                    {
                        return Ok(Self {
                            inner: ParakeetServerInner::WebSocket { port, child },
                        });
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }

                let _ = child.kill();
                Err("Parakeet STT server timed out waiting for port readiness.".to_string())
            }
            ParakeetBackendExe::OfflineCli(cli_exe) => Ok(Self {
                inner: ParakeetServerInner::OfflineCli {
                    exe: cli_exe.clone(),
                    encoder: paths.encoder.clone(),
                    decoder: paths.decoder.clone(),
                    joiner: paths.joiner.clone(),
                    tokens: paths.tokens.clone(),
                    threads,
                },
            }),
        }
    }

    pub fn transcribe(&self, samples_16k: &[f32]) -> Result<String, String> {
        if samples_16k.is_empty() {
            return Ok(String::new());
        }
        match &self.inner {
            ParakeetServerInner::WebSocket { port, .. } => {
                transcribe_over_ws(*port, 16_000, samples_16k)
            }
            ParakeetServerInner::OfflineCli {
                exe,
                encoder,
                decoder,
                joiner,
                tokens,
                threads,
            } => transcribe_via_offline_cli(
                exe,
                encoder,
                decoder,
                joiner,
                tokens,
                *threads,
                samples_16k,
            ),
        }
    }
}

impl Drop for ParakeetServer {
    fn drop(&mut self) {
        if let ParakeetServerInner::WebSocket { child, .. } = &mut self.inner {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn encode_wav_pcm16(sample_rate: u32, samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // Subchunk1Size (PCM)
    wav.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat (1 = PCM)
    wav.extend_from_slice(&1u16.to_le_bytes()); // NumChannels (1 = mono)
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // BlockAlign
    wav.extend_from_slice(&16u16.to_le_bytes()); // BitsPerSample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let pcm = (clamped * 32767.0).round() as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    wav
}

pub fn parse_offline_cli_output(stdout: &str, stderr: &str) -> String {
    for stream in [stdout, stderr] {
        for line in stream.lines().rev() {
            let trimmed = line.trim();
            if !trimmed.starts_with('{') {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if let Some(text) = val.get("text").and_then(|v| v.as_str()) {
                    return text.trim().to_string();
                }
            }
        }
    }
    String::new()
}

fn transcribe_via_offline_cli(
    exe: &Path,
    encoder: &Path,
    decoder: &Path,
    joiner: &Path,
    tokens: &Path,
    threads: usize,
    samples_16k: &[f32],
) -> Result<String, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let wav_path = std::env::temp_dir().join(format!("voice-overlay-utt-{nanos}.wav"));
    let wav_bytes = encode_wav_pcm16(16_000, samples_16k);
    fs::write(&wav_path, &wav_bytes)
        .map_err(|e| format!("Failed writing temp audio file: {e}"))?;

    let mut cmd = Command::new(exe);
    if let Some(bin_dir) = exe.parent() {
        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut joined = bin_dir.as_os_str().to_os_string();
        joined.push(";");
        joined.push(existing_path);
        cmd.env("PATH", joined);
        cmd.current_dir(bin_dir);
    }

    let output_res = cmd
        .arg(format!("--num-threads={threads}"))
        .arg(format!("--encoder={}", encoder.display()))
        .arg(format!("--decoder={}", decoder.display()))
        .arg(format!("--joiner={}", joiner.display()))
        .arg(format!("--tokens={}", tokens.display()))
        .arg("--model-type=nemo_transducer")
        .arg(&wav_path)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let _ = fs::remove_file(&wav_path);

    let output = output_res.map_err(|e| format!("Failed running sherpa-onnx-offline.exe: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() {
        let tail = stderr.lines().rev().take(4).collect::<Vec<_>>().join(" ");
        return Err(format!(
            "Parakeet offline STT failed ({}): {}",
            output.status,
            if tail.is_empty() {
                "unknown error"
            } else {
                &tail
            }
        ));
    }

    Ok(parse_offline_cli_output(&stdout, &stderr))
}

fn build_sherpa_audio_payload(sample_rate: u32, samples: &[f32]) -> Vec<u8> {
    let byte_len = (samples.len() * 4) as u32;
    let mut payload = Vec::with_capacity(8 + byte_len as usize);
    payload.extend_from_slice(&sample_rate.to_le_bytes());
    payload.extend_from_slice(&byte_len.to_le_bytes());
    for &s in samples {
        payload.extend_from_slice(&s.to_le_bytes());
    }
    payload
}

fn encode_ws_client_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0xA55A_1234);
    let mask = nanos.to_le_bytes();

    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65_535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    frame
}

fn read_ws_frame<R: Read>(reader: &mut R) -> Result<(bool, u8, Vec<u8>), String> {
    let mut header = [0u8; 2];
    reader
        .read_exact(&mut header)
        .map_err(|e| format!("WebSocket read header failed: {e}"))?;
    let fin = (header[0] & 0x80) != 0;
    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let len_code = header[1] & 0x7F;

    let payload_len: usize = match len_code {
        0..=125 => len_code as usize,
        126 => {
            let mut ext = [0u8; 2];
            reader
                .read_exact(&mut ext)
                .map_err(|e| format!("WebSocket read len16 failed: {e}"))?;
            u16::from_be_bytes(ext) as usize
        }
        127 => {
            let mut ext = [0u8; 8];
            reader
                .read_exact(&mut ext)
                .map_err(|e| format!("WebSocket read len64 failed: {e}"))?;
            u64::from_be_bytes(ext) as usize
        }
        _ => unreachable!(),
    };

    if payload_len > 8 * 1024 * 1024 {
        return Err("WebSocket response frame too large.".to_string());
    }

    let mut mask_key = [0u8; 4];
    if masked {
        reader
            .read_exact(&mut mask_key)
            .map_err(|e| format!("WebSocket read mask failed: {e}"))?;
    }

    let mut payload = vec![0u8; payload_len];
    reader
        .read_exact(&mut payload)
        .map_err(|e| format!("WebSocket read payload failed: {e}"))?;

    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask_key[i & 3];
        }
    }

    Ok((fin, opcode, payload))
}

fn extract_transcript(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        if let Some(text) = val.get("text").and_then(|v| v.as_str()) {
            return text.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn transcribe_over_ws(port: u16, sample_rate: u32, samples: &[f32]) -> Result<String, String> {
    let mut stream = TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        Duration::from_secs(5),
    )
    .map_err(|e| format!("Could not connect to local Parakeet server: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(123456789);
    let key = STANDARD.encode(nonce.to_le_bytes());

    let req = format!(
        "GET / HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("WebSocket handshake write failed: {e}"))?;

    // Read HTTP response headers up to \r\n\r\n
    let mut hdr_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    loop {
        stream
            .read_exact(&mut byte)
            .map_err(|e| format!("WebSocket handshake read failed: {e}"))?;
        hdr_buf.push(byte[0]);
        if hdr_buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if hdr_buf.len() > 8192 {
            return Err("WebSocket handshake header overflow.".to_string());
        }
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    if !hdr_str.contains("101") {
        return Err(format!(
            "WebSocket upgrade rejected: {}",
            hdr_str.lines().next().unwrap_or("")
        ));
    }

    let audio_payload = build_sherpa_audio_payload(sample_rate, samples);
    let bin_frame = encode_ws_client_frame(0x2, &audio_payload);
    stream
        .write_all(&bin_frame)
        .map_err(|e| format!("WebSocket audio write failed: {e}"))?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut message_bytes = Vec::new();
    loop {
        let (fin, opcode, payload) = read_ws_frame(&mut stream)?;
        match opcode {
            0x8 => {
                let close = encode_ws_client_frame(0x8, &[]);
                let _ = stream.write_all(&close);
                break;
            }
            0x9 => {
                let pong = encode_ws_client_frame(0xA, &payload);
                let _ = stream.write_all(&pong);
            }
            0xA => {}
            0x1 | 0x2 | 0x0 => {
                message_bytes.extend_from_slice(&payload);
                if fin {
                    break;
                }
            }
            _ => {}
        }
    }

    let done_frame = encode_ws_client_frame(0x1, b"Done");
    let _ = stream.write_all(&done_frame);
    let close_frame = encode_ws_client_frame(0x8, &[]);
    let _ = stream.write_all(&close_frame);

    let text = String::from_utf8_lossy(&message_bytes);
    Ok(extract_transcript(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_sherpa_payload_header_and_samples() {
        let payload = build_sherpa_audio_payload(16_000, &[0.25, -0.5]);
        assert_eq!(payload.len(), 16);
        assert_eq!(u32::from_le_bytes(payload[0..4].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(payload[4..8].try_into().unwrap()), 8);
        assert_eq!(f32::from_le_bytes(payload[8..12].try_into().unwrap()), 0.25);
        assert_eq!(f32::from_le_bytes(payload[12..16].try_into().unwrap()), -0.5);
    }

    #[test]
    fn encodes_wav_pcm16_header_and_samples() {
        let wav = encode_wav_pcm16(16_000, &[0.5, -1.0]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 4);
        assert_eq!(i16::from_le_bytes(wav[44..46].try_into().unwrap()), 16384);
        assert_eq!(i16::from_le_bytes(wav[46..48].try_into().unwrap()), -32767);
    }

    #[test]
    fn parses_offline_cli_stderr_json() {
        let stderr = "C:\\stt\\en.wav\n{\"lang\": \"en\", \"text\": \" Explain zero copy in Rust. \"}\n";
        assert_eq!(
            parse_offline_cli_output("", stderr),
            "Explain zero copy in Rust."
        );
    }

    #[test]
    fn extracts_json_and_plain_transcript() {
        assert_eq!(
            extract_transcript(r#"{"text": "  Tell me about Rust ownership. "}"#),
            "Tell me about Rust ownership."
        );
        assert_eq!(extract_transcript("  Hello world  "), "Hello world");
    }

    #[test]
    fn selects_release_exe_archive_over_debug_lib() {
        let urls = vec![
            (
                "sherpa-onnx-v2.0.3-win-x64-shared-md-debug-lib.tar.bz2".to_string(),
                "https://example.com/debug-lib.tar.bz2".to_string(),
            ),
            (
                "sherpa-onnx-v2.0.3-win-x64-shared-md-release-lib.tar.bz2".to_string(),
                "https://example.com/release-lib.tar.bz2".to_string(),
            ),
            (
                "sherpa-onnx-v2.0.3-win-x64-shared-mt-release-no-tts.tar.bz2".to_string(),
                "https://example.com/mt-release-no-tts.tar.bz2".to_string(),
            ),
        ];
        assert_eq!(
            select_windows_runtime_url(&urls).as_deref(),
            Some("https://example.com/mt-release-no-tts.tar.bz2")
        );
    }

    #[test]
    fn ws_frame_mask_roundtrip() {
        let frame = encode_ws_client_frame(0x2, b"hello");
        assert_eq!(frame[0], 0x82);
        assert_eq!(frame[1], 0x85);
        let mask = &frame[2..6];
        let unmasked: Vec<u8> = frame[6..]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i & 3])
            .collect();
        assert_eq!(unmasked.as_slice(), b"hello");
    }
}
