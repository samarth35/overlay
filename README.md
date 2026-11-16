# Choice Overlay

Choice Overlay reads one multiple-choice practice question from a selected part
of your Windows desktop and shows suggested choices with a short explanation.
It has a 48 × 48 px purple **1** bubble that opens its controls without switching
browser tabs. Use it in practice or other contexts where answer assistance is
permitted.

## Start

1. Extract the entire ZIP. You need Windows 10 or 11 and [Python 3.10+
   with Tcl/Tk](https://www.python.org/downloads/windows/). Use an x86-64 Python
   build for the bundled OCR engine. No pip packages are required.
2. Open **Start-Choice-Overlay.cmd**. **Scan only** works without an API key
   with local OCR. For cloud answers, choose **Cloud · DeepSeek** and enter your
   [DeepSeek API key](https://platform.deepseek.com/api_keys) in the masked field.
   The app also accepts the DEEPSEEK_API_KEY environment variable. It does not
   save the key to disk.
3. Open your practice question. You can use **Practice-Question.html** as an
   example and press **F11** in the browser for fullscreen. Position the
   setup window on the same monitor as the question.
4. Keep **Screen area · Local OCR (Tesseract)** for offline English OCR.
   **Windows OCR**, **DeepSeek OCR (cloud)**, and **DeepSeek-OCR-2 (local)**
   are also available under **Question source**.
5. Click **Select screen area**. Setup minimizes. Drag around one question
   and every choice. Press **Esc** or right-click to cancel.
6. Press **Ctrl + Shift + Space** to open or hide the panel. The page under the
   overlay keeps the mouse and the keyboard focus; every shortcut below is
   system wide and never activates the overlay. Move the bubble or the panel
   with **Ctrl + Shift + arrow keys**. **Scan only** displays the text and
   enables **Answer text**. **Scan & answer** runs both steps. Use **Settings**
   in the setup window to turn on automatic scan and answer.

The page under the overlay is never activated by the app: the bubble and the
answer panel are click-through, so the pointer and the keyboard stay with the
page you are reading. Every shortcut is registered system wide.

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+Space | Open or hide the answer panel |
| Ctrl+Shift+F2 | Scroll up one page |
| Ctrl+Shift+F3 | Scroll down one page |
| Ctrl+Shift+F7 | Scan only |
| Ctrl+Shift+F8 | Scan and answer |
| Ctrl+Shift+F9 | Answer from the last scan |
| Ctrl+Shift+← ↑ → ↓ | Move the bubble or the panel |

**Ctrl+Shift+F2** and **Ctrl+Shift+F3** scroll within the answer panel while
it is open. If all the text fits or you reach the edge, the scroll stops
there. Collapse the panel to scroll the window under the pointer instead.

The selected coordinates last until the app closes. If you move the question,
change fullscreen mode, or switch monitors, reselect the area. Reopen setup
from the taskbar to change settings or quit.

## Capture and providers

- **Local OCR (Tesseract)** uses the included English model and reads the
  selected area in memory. Use **Windows OCR** for your installed Windows
  OCR languages or if you have a 32-bit or ARM64 Python build.
- If local OCR detects a gap in an ordered set of lettered choices, the
  panel shows the recognized text so you can check the crop.
- **DeepSeek OCR (cloud)** sends the selected area as a PNG over HTTPS.
  It uses your DeepSeek API key and is billed separately from chat.
  DeepSeek does not document which model powers
  [this endpoint](https://api-docs.deepseek.com/guides/ocr/).
- **DeepSeek-OCR-2 (local)** sends the crop to the vLLM server on port 8765
  of this PC. See the setup below for the exact model from GitHub.
- The answer provider receives the extracted text. With **Cloud · DeepSeek**,
  the text goes to the
  [DeepSeek Chat Completions API](https://api-docs.deepseek.com/api/create-chat-completion).
  The overlay does not save screenshots or transcripts to disk.
- For a local provider, install [Ollama](https://ollama.com/download/windows),
  run 'ollama pull qwen3:4b', then select **Local · Ollama** with Ollama running.
  The app sends the question to 127.0.0.1:11434. Ollama's own settings
  determine whether its other cloud features are enabled.
- If screen OCR can't read the text, zoom in, select a tighter area, or switch
  the question source to **Copied text**. In that mode, copy a question with
  all its choices, then click the bubble. Scroll below the answer to compare
  the recognized text with the question. Diagrams aren't sent to the model.
- The overlay is a normal visible Windows window. Browser fullscreen is
  different from a secured or exclusive fullscreen environment. The app
  provides no concealment or monitoring bypass.

## Run the exact DeepSeek-OCR-2 model locally

On Windows, use a working WSL Linux environment and compatible GPU following
the [vLLM installation instructions](https://docs.vllm.ai/en/latest/getting_started/installation/gpu/).
The [DeepSeek-OCR-2 model](https://github.com/deepseek-ai/DeepSeek-OCR-2)
downloads when you first start it. In the extracted app folder, run this in
the Linux shell after installing a version of vLLM that supports DeepSeek-OCR-2.

    vllm serve deepseek-ai/DeepSeek-OCR-2 --trust-remote-code --host 127.0.0.1 --port 8765 \
      --chat-template ./OCR2-chat-template.jinja --chat-template-content-format openai \
      --max-model-len 4096 --limit-mm-per-prompt '{"image":1}'

Once the server is ready, choose **Screen area · DeepSeek-OCR-2 (local)**.
Keep it running while using this mode. **Local · Ollama** is a separate answer
provider you can select to keep the answer request on this PC too.
