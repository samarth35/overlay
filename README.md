# Interview & Assessment Overlay

A native Windows (**Rust + GPUI**) click-through, screen-share-stealth floating assistant combining **live voice teleprompter support (Interview Mode)** and **screen-capture multiple-choice assistance (Assessment Mode)** in a single standalone `.exe`.

Designed for **authorized practice, mock interviews, accessibility, and self-study** where assistance is permitted.

## Highlights

- **Single Portable `.exe`**: Zero Python, Node, or external installer required. Launching `InterviewAssessmentOverlay.exe` automatically creates a **`Interview & Assessment Overlay`** shortcut on your Desktop.
- **Screen-Share Stealth**: Uses Win32 `WDA_EXCLUDEFROMCAPTURE` so Setup, Floating Panel, Status Dot, and Area Picker remain invisible to screen sharing and recordings (toggleable anytime).
- **Non-Intrusive Frosted Glass UI**: Click-through (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) floating overlay in **Dark** obsidian or **White** frosted glass with shared **Opacity (`35%` Ghost to `94%` Solid)** and **Text Size (`S` / `M` / `L`)** controls across both modes.
- **Local-First Audio & Privacy**: Your DeepSeek API key is encrypted per-Windows-user via DPAPI (`%APPDATA%\Voice Overlay\settings.json`), and speech-to-text runs locally on CPU via **NVIDIA Parakeet TDT 0.6B v3 INT8** (`sherpa-onnx`).

---

## Quick Start

1. Download **`InterviewAssessmentOverlay.exe`** from [GitHub Releases](https://github.com/samarth35/overlay/releases).
2. Double-click `InterviewAssessmentOverlay.exe`. It automatically adds an **`Interview & Assessment Overlay`** shortcut to your Desktop.
3. Choose your assistant mode at the top of Setup:
   - **Interview (Voice)** — live speech-to-reply teleprompter
   - **Assessment (Choice)** — screen-capture MCQ solver
4. Enter your [DeepSeek API key](https://platform.deepseek.com/api_keys) in the masked field (or set `DEEPSEEK_API_KEY`).

---

## Mode 1: Interview (Voice)

Captures incoming call/speaker audio and/or your microphone via native Windows **WASAPI**, transcribes utterances locally with **Parakeet TDT 0.6B v3 INT8**, and streams concise, natural spoken replies from **DeepSeek V4.1 Flash (`deepseek-flash`)**.

- **Audio Source Options**:
  - **Device Only** *(default)*: Captures *only* speaker/browser-tab playback via WASAPI loopback (ignores room noise and your own mic).
  - **Device + Mic**: Mixes speaker/tab loopback and your selected microphone simultaneously (ideal for mock interviews or capturing both speakers cleanly).
  - **Mic Only**: Captures only your selected microphone for solo rehearsal.
- **Microphone Selection**: Enumerates active Windows capture devices so you can pick your exact headset or mic (with `Refresh`).
- **Voice Controls**: Configurable **Teleprompter Mode** (`Interview`, `Technical`, `Meeting`, `General`), **Reply Length** (`Short`, `Normal`, `Detailed`), **Resume / Custom Context**, **Voice Gate** (`Low`, `Normal`, `Strict`), **Pause Trigger** (`0.7s` / `1.0s` / `1.4s`), optional `Heard:` transcript banner, and 30-turn history navigation.
- *First Run*: Automatically downloads `sherpa-onnx` Windows runtime and `sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8` (~640 MB) to `%APPDATA%\Voice Overlay\stt\`.

---

## Mode 2: Assessment (Choice)

Reads a selected screen region and displays structured answers + concise explanations in the same sleek frosted-glass floating panel.

- **Assessment Engines**:
  - **Vision** *(default)*: Sends the cropped region PNG directly to DeepSeek (`deepseek-flash`) — handles diagrams, math, code snippets, and image options.
  - **Tesseract**: Optional local English OCR if an external `ocr_runtime\` folder is placed alongside the `.exe`.
- **Drag Area Selector**: Click **Select screen area** and drag a box around one question and all options (`Esc` or Right-click to cancel).
- **Watch Mode (`Ctrl+Shift+F10`)**: Samples the selected screen area in memory every 400 ms (ignoring the overlay itself and active pointer drags), waits for motion to settle, and auto-scans when a new question exceeds your sensitivity threshold (`1/6` to `6/6`).

---

## Shared Overlay Preferences

Both modes share identical look-and-feel and privacy settings:

| Setting | Options |
| --- | --- |
| **Panel Opacity** | `35% Ghost`, `55% Glass`, `78% Balanced`, `94% Solid` |
| **Text Size** | `S` (15 px), `M` (18 px), `L` (22 px) |
| **Theme** | `Dark` (Obsidian Glass), `White` (Frosted Light) |
| **Screen Share Stealth** | `WDA_EXCLUDEFROMCAPTURE` toggle across all overlay windows |

---

## Global Hotkeys (`Ctrl + Shift + ...`)

All hotkeys work system-wide without stealing focus from your browser or call window:

| Shortcut | Interview (Voice) | Assessment (Choice) |
| --- | --- | --- |
| `Ctrl+Shift+Space` | Toggle floating panel ↔ status dot | Toggle floating panel ↔ status dot (scans if auto/pending) |
| `Ctrl+Shift+F8` | Flush buffered audio & answer now | Capture & answer selected area now |
| `Ctrl+Shift+F9` | Minimize / restore Setup window | Minimize / restore Setup window |
| `Ctrl+Shift+F10` | Pause / resume audio capture | Toggle Watch for new questions |
| `Ctrl+Shift+[` / `]` | Previous / next turn in history | Decrease / increase Watch sensitivity |
| `Ctrl+Shift+F2` / `F3` | Scroll reply panel up / down | Scroll answer panel (or underlying page when collapsed) |
| `Ctrl+Shift+← ↑ → ↓` | Nudge overlay panel / dot position | Nudge overlay panel / dot position |

---

## Building from Source (Windows)

Requires Windows 10/11, the Rust MSVC toolchain (`stable-x86_64-pc-windows-msvc`), and Windows SDK / MSVC build tools:

```powershell
cargo test
cargo build --release
```

The release executable is built at `target\release\voice-overlay.exe`.

---

## License & Credits

- Released under the [MIT License](LICENSE).
- Original Rust + GPUI rewrite of [`samarth35/overlay`](https://github.com/samarth35/overlay).
- Powered by open-source software and models including **GPUI** (Zed Industries, Apache-2.0), **NVIDIA Parakeet TDT 0.6B v3** (CC-BY-4.0), **sherpa-onnx** (Apache-2.0), and **windows-rs** (MIT/Apache-2.0). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for complete component attributions and license details.
