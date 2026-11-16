"""Windows desktop overlay for reviewing practice questions."""

import ctypes
from ctypes import wintypes
from dataclasses import dataclass
import os
from pathlib import Path
from collections import deque
from queue import Empty, SimpleQueue
import sys
from threading import Thread
import tkinter as tk
from tkinter import messagebox, ttk

from answers import Answer, AnswerError, answer_question
from deepseek_ocr import hosted_text, local_ocr2_text
from page_scroll import scroll_page
from screen_ocr import capture, looks_incomplete, read_text
from tesseract_ocr import available as tesseract_available, read_tesseract


if sys.platform != "win32":
    sys.exit("The Choice Overlay desktop interface requires Windows.")


BACKGROUND = "#f3f5f0"
FOREGROUND = "#182c25"
MUTED = "#466158"
PANEL = "#142621"
ACCENT = "#bce8a4"
PANEL_TEXT = "#edf7ef"
FONT = "Segoe UI"

WM_HOTKEY = 0x0312
GWLP_WNDPROC = -4
GWL_EXSTYLE = -20
WS_EX_LAYERED = 0x00080000
WS_EX_NOACTIVATE = 0x08000000
WS_EX_TRANSPARENT = 0x00000020
LWA_ALPHA = 0x00000002
MODIFIERS = 0x0002 | 0x0004 | 0x4000  # Ctrl, Shift, no repeat
VK_SPACE = 0x20
VK_F2, VK_F3, VK_F7, VK_F8, VK_F9 = 0x71, 0x72, 0x76, 0x77, 0x78
VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN = 0x25, 0x26, 0x27, 0x28
NUDGE = 40
COMMANDS = (
    (1, "toggle", VK_SPACE),
    (2, "scroll-up", VK_F2),
    (3, "scroll-down", VK_F3),
    (4, "scan", VK_F7),
    (5, "answer", VK_F8),
    (6, "reuse", VK_F9),
    (7, "left", VK_LEFT),
    (8, "up", VK_UP),
    (9, "right", VK_RIGHT),
    (10, "down", VK_DOWN),
)
SW_HIDE = 0
SWP_NOSIZE = 0x0001
SWP_NOACTIVATE = 0x0010
SWP_SHOWWINDOW = 0x0040
HWND_TOPMOST = wintypes.HWND(-1)

LRESULT = ctypes.c_ssize_t
WNDPROC = ctypes.WINFUNCTYPE(
    LRESULT, wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM,
)


class MonitorInfo(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD),
        ("monitor", wintypes.RECT),
        ("work", wintypes.RECT),
        ("flags", wintypes.DWORD),
    ]


def windows_api():
    api = ctypes.WinDLL("user32", use_last_error=True)
    pointer_suffix = "PtrW" if ctypes.sizeof(ctypes.c_void_p) == 8 else "W"
    api.get_window_long = getattr(api, "GetWindowLong" + pointer_suffix)
    api.set_window_long = getattr(api, "SetWindowLong" + pointer_suffix)
    declarations = [
        (api.get_window_long, [wintypes.HWND, ctypes.c_int], ctypes.c_ssize_t),
        (api.set_window_long, [wintypes.HWND, ctypes.c_int, ctypes.c_ssize_t], ctypes.c_ssize_t),
        (api.SetLayeredWindowAttributes, [wintypes.HWND, wintypes.DWORD, ctypes.c_ubyte, wintypes.DWORD], wintypes.BOOL),
        (api.CallWindowProcW, [ctypes.c_void_p, wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM], LRESULT),
        (api.RegisterHotKey, [wintypes.HWND, ctypes.c_int, wintypes.UINT, wintypes.UINT], wintypes.BOOL),
        (api.UnregisterHotKey, [wintypes.HWND, ctypes.c_int], wintypes.BOOL),
        (api.ShowWindow, [wintypes.HWND, ctypes.c_int], wintypes.BOOL),
        (api.SetWindowPos, [wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.UINT], wintypes.BOOL),
        (api.SetProcessDpiAwarenessContext, [ctypes.c_void_p], wintypes.BOOL),
        (api.GetAncestor, [wintypes.HWND, wintypes.UINT], wintypes.HWND),
        (api.GetForegroundWindow, [], wintypes.HWND),
        (api.GetWindowRect, [wintypes.HWND, ctypes.POINTER(wintypes.RECT)], wintypes.BOOL),
        (api.GetMonitorInfoW, [wintypes.HMONITOR, ctypes.POINTER(MonitorInfo)], wintypes.BOOL),
        (api.MonitorFromWindow, [wintypes.HWND, wintypes.DWORD], wintypes.HMONITOR),
        (api.GetCursorPos, [ctypes.POINTER(wintypes.POINT)], wintypes.BOOL),
        (api.MonitorFromRect, [ctypes.POINTER(wintypes.RECT), wintypes.DWORD], wintypes.HMONITOR),
    ]
    for function, arguments, result in declarations:
        function.argtypes = arguments
        function.restype = result
    return api


class WindowHook:
    """Keep a native window procedure alive until the Tk window is destroyed."""

    def __init__(self, api, handle, callback):
        self.api = api
        self.handle = handle
        self.callback = callback
        self.procedure = WNDPROC(self.dispatch)
        pointer = ctypes.cast(self.procedure, ctypes.c_void_p).value
        ctypes.set_last_error(0)
        self.previous = api.set_window_long(handle, GWLP_WNDPROC, ctypes.c_ssize_t(pointer).value)
        if not self.previous:
            raise ctypes.WinError(ctypes.get_last_error())

    def dispatch(self, handle, message, wparam, lparam):
        result = self.callback(message, wparam)
        if result is not None:
            return result
        return self.api.CallWindowProcW(self.previous, handle, message, wparam, lparam)

    def close(self):
        self.api.set_window_long(self.handle, GWLP_WNDPROC, self.previous)


def monitor_rect(api, monitor, *, work=False):
    info = MonitorInfo()
    info.size = ctypes.sizeof(MonitorInfo)
    if not api.GetMonitorInfoW(monitor, ctypes.byref(info)):
        raise ctypes.WinError(ctypes.get_last_error())
    return info.work if work else info.monitor


class FloatingWindow:
    def attach(self, api, *, color_keyed=False):
        self.api = api
        self.visible = False
        self.window.deiconify()
        self.window.update_idletasks()
        self.handle = api.GetAncestor(self.window.winfo_id(), 2)
        if not self.handle:
            raise ctypes.WinError()
        api.ShowWindow(self.handle, SW_HIDE)
        style = api.get_window_long(self.handle, GWL_EXSTYLE)
        ctypes.set_last_error(0)
        previous = api.set_window_long(
            self.handle, GWL_EXSTYLE, style | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
        )
        if not previous and ctypes.get_last_error():
            raise ctypes.WinError(ctypes.get_last_error())
        # A layered window needs an alpha or a color key. Tk already set a color
        # key on the bubble, and replacing it would make the mask opaque.
        if not color_keyed and not api.SetLayeredWindowAttributes(self.handle, 0, 255, LWA_ALPHA):
            raise ctypes.WinError(ctypes.get_last_error())

    def show(self, monitor, anchor=None):
        work = monitor_rect(self.api, monitor, work=True)
        rect = wintypes.RECT()
        if not self.api.GetWindowRect(self.handle, ctypes.byref(rect)):
            raise ctypes.WinError(ctypes.get_last_error())
        width = rect.right - rect.left
        height = rect.bottom - rect.top
        x, y = anchor if anchor is not None else (work.right - width - 20, work.top + 20)
        x = max(work.left, min(x, work.right - width))
        y = max(work.top, min(y, work.bottom - height))
        flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW
        if not self.api.SetWindowPos(self.handle, HWND_TOPMOST, x, y, 0, 0, flags):
            raise ctypes.WinError(ctypes.get_last_error())
        self.visible = True
        return x, y

    def hide(self):
        self.api.ShowWindow(self.handle, SW_HIDE)
        self.visible = False

    def close(self):
        self.window.destroy()


class Bubble(FloatingWindow):
    def __init__(self, root, api):
        mask = "#ff00ff"
        self.window = tk.Toplevel(root, background=mask)
        self.window.withdraw()
        self.window.title("Choice Overlay Bubble")
        self.window.overrideredirect(True)
        self.window.attributes("-transparentcolor", mask)
        self.image = tk.PhotoImage(master=self.window, file=str(Path(__file__).with_name("bubble.png")))
        self.window.geometry(f"{self.image.width()}x{self.image.height()}+40+40")
        face = tk.Canvas(
            self.window, background=mask, highlightthickness=0, borderwidth=0,
        )
        face.pack(fill="both", expand=True)
        face.create_image(0, 0, image=self.image, anchor="nw")
        self.attach(api, color_keyed=True)


class RegionPicker:
    def __init__(self, root, api, monitor, finish):
        self.api = api
        self.finish = finish
        self.bounds = monitor_rect(api, monitor)
        self.origin = None
        self.outline = None
        self.window = tk.Toplevel(root)
        self.window.overrideredirect(True)
        self.window.attributes("-alpha", 0.38)
        self.canvas = tk.Canvas(self.window, background="black", highlightthickness=0, cursor="crosshair")
        self.canvas.pack(fill="both", expand=True)
        width = self.bounds.right - self.bounds.left
        height = self.bounds.bottom - self.bounds.top
        self.canvas.create_text(
            width / 2, 36, text="Drag around one question and all its choices    |    Esc to cancel",
            font=(FONT, 15, "bold"), fill="white",
        )
        self.window.update_idletasks()
        handle = api.GetAncestor(self.window.winfo_id(), 2)
        if not api.SetWindowPos(
            handle, HWND_TOPMOST, self.bounds.left, self.bounds.top, width, height, SWP_SHOWWINDOW,
        ):
            self.window.destroy()
            raise ctypes.WinError(ctypes.get_last_error())
        self.canvas.bind("<ButtonPress-1>", self.start)
        self.canvas.bind("<B1-Motion>", self.move)
        self.canvas.bind("<ButtonRelease-1>", self.end)
        self.window.bind("<Escape>", lambda _: self.close(None))
        self.window.bind("<Button-3>", lambda _: self.close(None))
        self.window.focus_force()
        self.window.grab_set()

    def cursor(self):
        p = wintypes.POINT()
        self.api.GetCursorPos(ctypes.byref(p))
        return (
            min(self.bounds.right, max(self.bounds.left, p.x)),
            min(self.bounds.bottom, max(self.bounds.top, p.y)),
        )

    def start(self, _):
        self.origin = self.cursor()
        if self.outline is not None:
            self.canvas.delete(self.outline)
        self.outline = self.canvas.create_rectangle(0, 0, 0, 0, outline="#bce8a4", width=4)
        self.move(None)

    def move(self, _):
        if self.origin is not None:
            x, y = self.cursor()
            left, top = self.bounds.left, self.bounds.top
            self.canvas.coords(self.outline, self.origin[0] - left, self.origin[1] - top, x - left, y - top)

    def end(self, _):
        if self.origin is None:
            return
        x, y = self.cursor()
        left, right = sorted((self.origin[0], x))
        top, bottom = sorted((self.origin[1], y))
        self.close((left, top, right, bottom) if right - left >= 40 and bottom - top >= 40 else None)

    def close(self, region):
        self.window.grab_release()
        self.window.destroy()
        self.finish(region)


class AnswerPanel(FloatingWindow):
    def __init__(self, root, api, scan, answer, answer_text):
        self.api = api
        self.visible = False
        self.window = tk.Toplevel(root, background=PANEL)
        self.window.withdraw()
        self.window.title("Choice Overlay Answer")
        self.window.overrideredirect(True)
        self.window.geometry("560x350+40+40")

        outer = tk.Frame(self.window, background=PANEL, padx=17, pady=12, highlightbackground="#527065", highlightthickness=1)
        outer.pack(fill="both", expand=True)
        row = tk.Frame(outer, background=PANEL)
        row.pack(fill="x", pady=(0, 7))
        self.heading = tk.Label(
            row, background=PANEL, foreground=ACCENT, font=(FONT, 16, "bold"), anchor="w",
        )
        self.heading.pack(side="left")
        tk.Label(
            row, text="Ctrl + Shift + Space hides the panel", background=PANEL,
            foreground="#aec5bb", font=(FONT, 9),
        ).pack(side="right")

        actions = tk.Frame(outer, background=PANEL)
        actions.pack(side="bottom", anchor="w", pady=(7, 0))
        tk.Label(
            actions, text="Shortcuts work anywhere and never take focus from the question.",
            background=PANEL, foreground="#aec5bb", font=(FONT, 9), anchor="w",
        ).pack(side="bottom", fill="x", pady=(5, 0))
        buttons = tk.Frame(actions, background=PANEL)
        buttons.pack(side="top", anchor="w")
        self.actions = []
        for label, shortcut, command in (
            ("Scan only", "F7", scan), ("Scan & answer", "F8", answer), ("Answer text", "F9", answer_text),
        ):
            button = tk.Button(
                buttons, text=f"{label}  ·  Ctrl+Shift+{shortcut}", command=command, takefocus=False,
                relief="flat", background="#2c453d", foreground=PANEL_TEXT, activebackground="#38584f",
                activeforeground=PANEL_TEXT, disabledforeground="#9cafaa", padx=7, pady=3,
                font=(FONT, 9, "bold"),
            )
            button.pack(side="left", padx=(0, 5))
            self.actions.append(button)
        body_frame = tk.Frame(outer, background=PANEL)
        body_frame.pack(fill="both", expand=True)
        scrollbar = ttk.Scrollbar(body_frame)
        scrollbar.pack(side="right", fill="y")
        self.body = tk.Text(
            body_frame, background=PANEL, foreground=PANEL_TEXT, font=(FONT, 13),
            highlightthickness=0, relief="flat", borderwidth=0, takefocus=False,
            wrap="word", cursor="arrow", padx=0, pady=4, spacing1=3,
            yscrollcommand=scrollbar.set,
        )
        self.body.tag_configure("choice", foreground=ACCENT, font=(FONT, 13, "bold"))
        self.body.tag_configure("source", foreground="#aec5bb", font=(FONT, 11))
        self.body.pack(side="left", fill="both", expand=True)
        scrollbar.configure(command=self.body.yview)
        self.render("Choice Overlay", "Choose what to do with the question on screen.")
        self.set_actions(False, False)
        self.attach(api)

    def scroll_pages(self, direction):
        self.body.yview_scroll(direction, "pages")

    def set_actions(self, busy, has_text):
        for button in self.actions[:2]:
            button.configure(state="disabled" if busy else "normal")
        self.actions[2].configure(state="normal" if has_text and not busy else "disabled")

    def render(self, heading, description, answer=None, recognized_text=None):
        self.heading.configure(text=heading)
        self.body.configure(state="normal")
        self.body.delete("1.0", "end")
        if answer and answer.choices:
            for choice in answer.choices:
                self.body.insert("end", f"{choice.label}  ", "choice")
                self.body.insert("end", f"{choice.text}\n")
            self.body.insert("end", "\n")
        self.body.insert("end", description)
        if recognized_text:
            self.body.insert("end", "\n\nSCREEN TEXT\n" + recognized_text, "source")
        self.body.configure(state="disabled")
        self.body.yview_moveto(0.0)


@dataclass(frozen=True)
class ReviewResult:
    answer: Answer | None
    recognized_text: str | None
    error: str = ""
    scan_only: bool = False


class ChoiceOverlay:
    def __init__(self, root, api):
        self.root = root
        self.api = api
        self.results = SimpleQueue()
        self.commands = deque()
        self.busy = False
        self.anchor = None
        self.panel_anchor = None
        self.region = None
        self.picker = None
        self.expanded = False
        self.capture_id = None
        self.monitor = None
        self.provider = tk.StringVar(value="deepseek")
        self.default_source = "tesseract" if tesseract_available() else "screen"
        self.source = tk.StringVar(value=self.default_source)
        self.auto_answer = tk.BooleanVar(value=False)
        self.review_text = None
        self.key = tk.StringVar(value=os.environ.get("DEEPSEEK_API_KEY", ""))
        self.status = tk.StringVar(value="Ready")
        self.build_setup()
        root.update_idletasks()
        self.panel = AnswerPanel(
            root, self.api,
            lambda: self.request_answer(scan_only=True), self.request_answer,
            lambda: self.request_answer(reuse_text=True),
        )
        self.bubble = Bubble(root, self.api)
        self.handle = api.GetAncestor(root.winfo_id(), 2)
        self.hook = WindowHook(api, self.handle, self.on_native_message)
        self.hotkeys = {
            identifier: command
            for identifier, command, key in COMMANDS
            if api.RegisterHotKey(self.handle, identifier, MODIFIERS, key)
        }
        self.set_ready()
        root.bind("<Map>", self.on_root_shown)
        root.protocol("WM_DELETE_WINDOW", self.close)
        self.poll_id = root.after(40, self.poll)

    def build_setup(self):
        root = self.root
        root.title("Choice Overlay")
        root.configure(background=BACKGROUND)
        root.resizable(False, False)
        container = tk.Frame(root, background=BACKGROUND, padx=25, pady=20)
        container.pack(fill="both", expand=True)

        def section(text, size=10, weight="normal", color=FOREGROUND, space=0):
            label = tk.Label(
                container, text=text, background=BACKGROUND, foreground=color,
                font=(FONT, size, weight), anchor="w", justify="left", wraplength=400,
            )
            label.pack(fill="x", pady=(space, 0))

        section("Choice Overlay", size=22, weight="bold")
        section(
            "The overlay never takes the pointer or the keyboard focus. Press Ctrl + Shift + Space to open or "
            "hide the panel, and Ctrl + Shift + arrow keys to move it.",
            color=MUTED, space=5,
        )
        section("Answer provider", weight="bold", space=19)
        ttk.Radiobutton(
            container, text="Local · Ollama", variable=self.provider, value="local",
            command=self.update_settings,
        ).pack(anchor="w", pady=(4, 0))
        ttk.Radiobutton(
            container, text="Cloud · DeepSeek", variable=self.provider, value="deepseek",
            command=self.update_settings,
        ).pack(anchor="w", pady=(4, 0))
        self.provider_info = tk.Label(
            container, background=BACKGROUND, foreground=MUTED, font=(FONT, 10),
            anchor="w", justify="left", wraplength=400,
        )
        self.provider_info.pack(fill="x", pady=(6, 0))
        section("DeepSeek API key (session only)", weight="bold", space=15)
        self.key_entry = ttk.Entry(container, textvariable=self.key, show="*", width=52)
        self.key_entry.pack(fill="x", pady=(4, 0))
        section("Question source", weight="bold", space=16)
        for label, value in (
            ("Screen area · Local OCR (Tesseract)", "tesseract"),
            ("Screen area · Windows OCR", "screen"),
            ("Screen area · DeepSeek OCR (cloud)", "hosted_ocr"),
            ("Screen area · DeepSeek-OCR-2 (local)", "local_ocr2"),
            ("Copied text", "clipboard"),
        ):
            ttk.Radiobutton(
                container, text=label, variable=self.source, value=value, command=self.update_settings,
            ).pack(anchor="w", pady=(3, 0))
        ttk.Button(container, text="Select screen area", command=self.choose_region).pack(anchor="w", pady=(7, 0))
        self.source_info = tk.Label(
            container, background=BACKGROUND, foreground=MUTED, font=(FONT, 10),
            anchor="w", justify="left", wraplength=400,
        )
        self.source_info.pack(fill="x", pady=(7, 0))
        ttk.Checkbutton(
            container, text="Scan and answer automatically when opened", variable=self.auto_answer,
        ).pack(anchor="w", pady=(9, 0))
        ttk.Separator(container).pack(fill="x", pady=(18, 7))
        footer = tk.Frame(container, background=BACKGROUND)
        footer.pack(fill="x")
        tk.Label(
            footer, textvariable=self.status, background=BACKGROUND, foreground=MUTED, font=(FONT, 9),
        ).pack(side="left")
        ttk.Button(footer, text="Show bubble", command=self.enable_bubble).pack(side="right")
        self.update_settings()

    def update_settings(self):
        cloud = self.provider.get() == "deepseek"
        source = self.source.get()
        self.key_entry.configure(state="normal" if cloud or source == "hosted_ocr" else "disabled")
        description = (
            "Sends the question text to DeepSeek for a suggested answer."
            if cloud else "Uses the Ollama model installed on this PC. Run ollama pull qwen3:4b to set it up."
        )
        self.provider_info.configure(text=description)
        self.source_info.configure(text={
            "tesseract": "Reads English text on this PC. OCR needs no API key.",
            "screen": "Windows reads the selected area on this PC.",
            "hosted_ocr": "Uploads the selected area to DeepSeek for OCR using your API key.",
            "local_ocr2": "Reads the selected area with DeepSeek-OCR-2 on a local vLLM server.",
            "clipboard": "Copy the full question and its choices before opening the bubble.",
        }[source])

    def on_native_message(self, message, wparam):
        if message == WM_HOTKEY:
            command = self.hotkeys.get(int(wparam))
            if command is not None:
                self.commands.append(command)
                return 0
        return None

    def on_root_shown(self, event=None):
        if event is not None and event.widget is not self.root:
            return
        if self.expanded or self.bubble.visible:
            self.expanded = False
            self.panel.hide()
            self.bubble.hide()

    def run_command(self, command):
        try:
            if command == "toggle":
                if self.expanded:
                    self.collapse()
                else:
                    self.open_panel()
            elif command == "scan":
                self.request_answer(scan_only=True)
            elif command == "answer":
                self.request_answer()
            elif command == "reuse":
                self.request_answer(reuse_text=True)
            elif command in ("scroll-up", "scroll-down"):
                self.scroll(-1 if command == "scroll-up" else 1)
            else:
                self.nudge(command)
        except OSError as exc:
            self.status.set(f"Shortcut failed (Windows error {exc.winerror}).")

    def set_ready(self):
        missing = len(COMMANDS) - len(self.hotkeys)
        if not missing:
            self.status.set("Ready")
        elif missing == len(COMMANDS):
            self.status.set("Shortcuts unavailable; another app may already own them.")
        else:
            self.status.set(f"{missing} shortcuts unavailable; another app may already own them.")

    def poll(self):
        while self.commands:
            self.run_command(self.commands.popleft())
        try:
            result = self.results.get_nowait()
        except Empty:
            pass
        else:
            self.busy = False
            self.set_ready()
            if isinstance(result, ReviewResult):
                answer = result.answer
                heading = "Could not answer"
                description = result.error
                if answer is not None:
                    heading = "Suggested answer" if answer.choices else "Needs clarification"
                    description = answer.explanation
                elif result.scan_only and not result.error:
                    heading = "Text captured"
                    description = "Review the text below. Choose Answer text to send it to the answer provider."
                    self.review_text = result.recognized_text
                self.panel.render(heading, description, answer, result.recognized_text)
            else:
                self.panel.render("Could not answer", result)
            self.panel.set_actions(self.busy, self.review_text is not None)
        self.poll_id = self.root.after(40, self.poll)

    def active_monitor(self):
        if self.region and self.source.get() != "clipboard":
            rect = wintypes.RECT(*self.region)
            monitor = self.api.MonitorFromRect(ctypes.byref(rect), 0)
            if monitor:
                return monitor
        return self.api.MonitorFromWindow(self.api.GetForegroundWindow(), 2)

    def enable_bubble(self):
        if self.capture_id is not None:
            return
        self.monitor = self.active_monitor()
        self.root.iconify()
        self.collapse()

    def show_panel(self, anchor=None):
        if anchor is None:
            anchor = self.panel_anchor if self.panel_anchor is not None else self.anchor
        self.panel_anchor = self.panel.show(self.monitor or self.active_monitor(), anchor)

    def open_panel(self):
        if self.picker:
            return
        self.monitor = self.active_monitor()
        self.expanded = True
        self.bubble.hide()
        if self.auto_answer.get() and not self.busy:
            self.request_answer()
        elif self.capture_id is None:
            self.show_panel()

    def collapse(self):
        self.expanded = False
        self.panel.hide()
        if self.capture_id is None:
            self.anchor = self.bubble.show(self.monitor or self.active_monitor(), self.anchor)

    def scroll(self, direction):
        if self.panel.visible:
            self.panel.scroll_pages(direction)
            return
        Thread(target=self.run_scroll, args=(direction,), daemon=True).start()

    def run_scroll(self, direction):
        try:
            method = scroll_page(direction)
        except Exception:
            method = None
        if method is None:
            self.status.set("Could not scroll the window under the pointer.")

    def nudge(self, command):
        step = {"left": (-NUDGE, 0), "right": (NUDGE, 0), "up": (0, -NUDGE), "down": (0, NUDGE)}[command]
        if self.panel.visible and self.panel_anchor is not None:
            origin = self.panel_anchor
        elif self.bubble.visible and self.anchor is not None:
            origin = self.anchor
        else:
            return
        target = (origin[0] + step[0], origin[1] + step[1])
        if self.panel.visible:
            self.show_panel(target)
        else:
            self.anchor = self.bubble.show(self.monitor or self.active_monitor(), target)

    def choose_region(self):
        if self.busy or self.picker:
            return
        monitor = self.api.MonitorFromWindow(self.handle, 2)
        self.bubble.hide()
        self.panel.hide()
        self.expanded = False
        self.root.iconify()
        try:
            self.picker = RegionPicker(self.root, self.api, monitor, self.finish_region)
        except OSError:
            self.root.deiconify()
            self.status.set("Could not open the area selector.")

    def finish_region(self, region):
        self.picker = None
        if region is None:
            self.root.deiconify()
            self.status.set("Area not changed.")
            return
        self.region = region
        self.review_text = None
        self.panel.set_actions(False, False)
        if self.source.get() == "clipboard":
            self.source.set(self.default_source)
        self.update_settings()
        self.status.set("Capture area ready")
        self.monitor = self.active_monitor()
        self.collapse()

    def request_answer(self, *, scan_only=False, reuse_text=False):
        if self.picker or self.busy:
            return
        self.monitor = self.active_monitor()
        self.expanded = True
        self.bubble.hide()
        provider, key = self.provider.get(), self.key.get().strip()
        source = self.source.get()
        try:
            if ((provider == "deepseek" and not scan_only) or (source == "hosted_ocr" and not reuse_text)) and not key:
                raise AnswerError("Enter your DeepSeek API key in the Choice Overlay setup window.")
            if reuse_text:
                if self.review_text is None:
                    raise AnswerError("Choose Scan only first to capture text.")
                question = self.review_text
            elif source != "clipboard":
                if not self.region:
                    raise AnswerError("Use Select screen area in setup. Drag around one question and all its choices.")
                if self.root.state() == "normal":
                    raise AnswerError("Use Show bubble in setup to move the settings window out of your capture.")
                bounds = monitor_rect(self.api, self.monitor)
                left, top, right, bottom = self.region
                if not (bounds.left <= left < right <= bounds.right and bounds.top <= top < bottom <= bounds.bottom):
                    raise AnswerError("The display layout changed. Select the screen area again.")
                self.panel.hide()
                self.busy = True
                self.review_text = None
                self.panel.set_actions(True, False)
                self.status.set("Reading screen…")
                foreground = self.api.GetForegroundWindow()
                self.capture_id = self.root.after(
                    75, self.capture_question, self.region, foreground, source, provider, key, scan_only,
                )
                return
            else:
                try:
                    question = self.root.clipboard_get()
                except tk.TclError as exc:
                    raise AnswerError("Copy the practice question and all its choices, then try again.") from exc
                self.review_text = None
            self.busy = True
            self.panel.set_actions(True, self.review_text is not None)
            self.panel.render(
                "Reading copied text" if scan_only else "Finding an answer",
                "" if scan_only else "Waiting for the selected model…",
            )
            self.show_panel()
            self.start_worker(question, source, provider, key, scan_only, reuse_text)
        except (AnswerError, OSError) as exc:
            self.busy = False
            self.panel.render("Could not answer", str(exc))
            self.show_panel()

    def capture_question(self, region, foreground, source, provider, key, scan_only):
        self.capture_id = None
        foreground_matches = bool(foreground) and self.api.GetForegroundWindow() == foreground
        try:
            if not foreground_matches:
                raise AnswerError("The active window changed. Return to the question and read it again.")
            question = capture(region)
        except AnswerError as exc:
            self.results.put(str(exc))
        else:
            status = "Recognizing text…" if scan_only else "Recognizing text and finding a suggested answer…"
            self.panel.render("Reading the question", status)
            self.start_worker(question, source, provider, key, scan_only)
        if self.expanded:
            self.show_panel()
        else:
            self.anchor = self.bubble.show(self.monitor or self.active_monitor(), self.anchor)

    def start_worker(self, question, source, provider, key, scan_only, reuse_text=False):
        args = (question, source, provider, key, scan_only, reuse_text)
        Thread(target=self.run_answer, args=args, daemon=True).start()

    def run_answer(self, question, source, provider, key, scan_only, reuse_text):
        recognized = question if reuse_text else None
        try:
            if isinstance(question, bytes):
                if source == "hosted_ocr":
                    question = hosted_text(question, key)
                elif source == "local_ocr2":
                    question = local_ocr2_text(question)
                elif source == "tesseract":
                    question = read_tesseract(question)
                else:
                    question = read_text(question)
                recognized = question
                if source in ("screen", "tesseract") and looks_incomplete(recognized):
                    raise AnswerError(
                        "OCR appears to have missed choices. Zoom in and try again, or use another question source."
                    )
            if scan_only:
                recognized = question.strip()
                if not recognized:
                    raise AnswerError("No text found. Copy or select a question and its choices.")
                if key and recognized == key:
                    recognized = None
                    raise AnswerError("Copy or select a practice question instead of the DeepSeek key.")
                result = ReviewResult(None, recognized, scan_only=True)
            else:
                result = ReviewResult(answer_question(question, provider, key), recognized)
        except AnswerError as exc:
            result = ReviewResult(None, recognized, str(exc))
        except Exception:
            result = ReviewResult(None, recognized, "An unexpected error occurred. Try reading the question again.")
        self.results.put(result)

    def close(self):
        self.root.after_cancel(self.poll_id)
        if self.capture_id is not None:
            self.root.after_cancel(self.capture_id)
        for identifier in self.hotkeys:
            self.api.UnregisterHotKey(self.handle, identifier)
        self.hook.close()
        self.panel.close()
        self.bubble.close()
        self.root.destroy()


def main():
    api = windows_api()
    api.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))  # Per-monitor aware v2
    root = tk.Tk()
    try:
        ChoiceOverlay(root, api)
    except (OSError, RuntimeError) as exc:
        messagebox.showerror("Choice Overlay", str(exc), parent=root)
        root.destroy()
        return
    root.mainloop()


if __name__ == "__main__":
    main()
