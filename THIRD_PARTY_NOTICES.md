# Third-Party Notices & Attributions

This project (**Interview & Assessment Overlay**) is an original native Windows Rust + GPUI rewrite of `samarth35/overlay` (not a fork of any GPL/AGPL codebase). It integrates and interacts with the following third-party open-source projects, models, and services:

| Component | Author / Organization | License | Source / Link | Notes |
| --- | --- | --- | --- | --- |
| **GPUI** (`gpui` `0.2.2`) | Zed Industries | Apache-2.0 | https://github.com/zed-industries/zed | Hardware-accelerated GPU UI framework rendering the translucent Setup, floating Panel, Area Picker, and Status Dot windows. |
| **NVIDIA Parakeet TDT 0.6B v3** (INT8 ONNX export) | NVIDIA Corporation | CC-BY-4.0 | https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3 | Local English speech-to-text model downloaded on first Interview session launch into `%APPDATA%\Voice Overlay\stt\model\`. |
| **sherpa-onnx** | Next-gen Kaldi / k2-fsa Contributors | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx | Cross-platform ONNX speech inference runtime (`sherpa-onnx-offline-websocket-server.exe` / `sherpa-onnx-offline.exe`) downloaded at runtime on first Interview launch. |
| **windows-rs** (`windows` `0.58`) | Microsoft Corporation | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs | Safe Rust bindings for Win32 APIs (WASAPI loopback/capture, CoreAudio endpoint enumeration, DPAPI, DWM, Global Hotkeys, ShellLink). |
| **reqwest** (`0.12`) | Sean McArthur & Contributors | MIT OR Apache-2.0 | https://github.com/seanmonstar/reqwest | Blocking HTTP/SSE client for DeepSeek API requests and runtime downloads. |
| **serde** / **serde_json** (`1`) | Erick Tryzelaar & David Tolnay | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | Serialization and JSON parsing for settings, STT responses, and API payloads. |
| **async-channel** (`2`) | Stjepan Glavina & smol-rs Contributors | Apache-2.0 OR MIT | https://github.com/smol-rs/async-channel | Multi-producer/multi-consumer async channels between audio/OCR worker threads and GPUI UI loop. |
| **base64** (`0.22`) | Marshall Pierce & Contributors | MIT OR Apache-2.0 | https://github.com/marshallpierce/rust-base64 | DPAPI blob encoding and image payload encoding. |
| **png** (`0.17`) | Image-rs Contributors | MIT OR Apache-2.0 | https://github.com/image-rs/image-png | Fast PNG encoding for screen region captures in Assessment mode. |
| **raw-window-handle** (`0.6`) | Rust Windowing Contributors | MIT OR Apache-2.0 OR Zlib | https://github.com/rust-windowing/raw-window-handle | Interop between GPUI windows and raw Win32 `HWND` handles. |
| **Tesseract OCR** (optional) | Tesseract Contributors | Apache-2.0 | https://github.com/tesseract-ocr/tesseract | Optional local OCR engine if an external `ocr_runtime\` directory is placed next to the executable. |
| **DeepSeek API** (`deepseek-flash`) | DeepSeek | External API (BYOK) | https://platform.deepseek.com/ | Cloud inference service accessed via the user's own API key. |

## Runtime Model & Binary Redistribution Note

- The standalone release executable does **not** bundle the NVIDIA Parakeet model weights or `sherpa-onnx` binaries. On first launch in **Interview (Voice)** mode, the app downloads the official `k2-fsa/sherpa-onnx` ONNX export of `nvidia/parakeet-tdt-0.6b-v3` (CC-BY-4.0) and Windows x64 runtime (Apache-2.0) directly into `%APPDATA%\Voice Overlay\stt\`.
- Users must supply their own DeepSeek API key. Keys are encrypted at rest per Windows user account using Windows DPAPI (`CryptProtectData`).
