"""Read a user-selected Windows desktop region without saving a screenshot."""

import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import re
import struct
import subprocess

from answers import AnswerError


def function(dll, name, args, result):
    call = getattr(dll, name)
    call.argtypes, call.restype = args, result
    return call


def capture(region: tuple[int, int, int, int]) -> bytes:
    """Return a BMP of (left, top, right, bottom) in physical desktop pixels."""
    x, y, right, bottom = region
    width, height = right - x, bottom - y
    if width < 40 or height < 40 or max(width, height) > 8192 or width * height > 12_000_000:
        raise AnswerError("Select a smaller area containing one full question and its choices.")

    user = C.WinDLL("user32", use_last_error=True)
    gdi = C.WinDLL("gdi32", use_last_error=True)
    handle, integer = W.HANDLE, C.c_int
    get_dc = function(user, "GetDC", [W.HWND], handle)
    release_dc = function(user, "ReleaseDC", [W.HWND, handle], integer)
    create_dc = function(gdi, "CreateCompatibleDC", [handle], handle)
    delete_dc = function(gdi, "DeleteDC", [handle], W.BOOL)
    create_dib = function(gdi, "CreateDIBSection", [
        handle, C.c_void_p, W.UINT, C.POINTER(C.c_void_p), handle, W.DWORD,
    ], handle)
    select = function(gdi, "SelectObject", [handle, handle], handle)
    delete = function(gdi, "DeleteObject", [handle], W.BOOL)
    blit = function(gdi, "BitBlt", [handle, integer, integer, integer, integer,
                                    handle, integer, integer, W.DWORD], W.BOOL)

    size = width * height * 4
    info = struct.pack("<IiiHHIIiiII", 40, width, height, 1, 32, 0, size, 0, 0, 0, 0)
    screen = get_dc(None)
    memory = bitmap = previous = None
    try:
        if not screen or not (memory := create_dc(screen)):
            raise OSError("screen DC unavailable")
        address = C.c_void_p()
        bitmap = create_dib(screen, info, 0, C.byref(address), None, 0)
        if not bitmap or not address.value:
            raise OSError("bitmap unavailable")
        old = select(memory, bitmap)
        if not old or old == C.c_void_p(-1).value:
            raise OSError("bitmap could not be selected")
        previous = old
        if not blit(memory, 0, 0, width, height, screen, x, y, 0x40CC0020):
            raise OSError("desktop pixels unavailable")
        gdi.GdiFlush()
        pixels = C.string_at(address, size)
        return struct.pack("<2sIHHI", b"BM", 54 + size, 0, 0, 54) + info + pixels
    except OSError as exc:
        raise AnswerError("Windows could not capture that area. Return to your practice question and try again.") from exc
    finally:
        if previous:
            select(memory, previous)
        if bitmap:
            delete(bitmap)
        if memory:
            delete_dc(memory)
        if screen:
            release_dc(None, screen)


def read_text(image: bytes) -> str:
    powershell = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    script = Path(__file__).with_name("Read-ScreenText.ps1")
    env = {name: value for name, value in os.environ.items() if name.upper() != "DEEPSEEK_API_KEY"}
    try:
        # Use the bundled, static command as code; stdin is reserved for the
        # binary bitmap. No OCR content is interpolated into the command.
        command = script.read_text(encoding="utf-8")
        result = subprocess.run(
            [str(powershell), "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", command],
            input=image, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW, timeout=20, env=env,
        )
    except subprocess.TimeoutExpired as exc:
        raise AnswerError("Screen text recognition timed out. Try a smaller area.") from exc
    except OSError as exc:
        raise AnswerError("Could not start Windows PowerShell for screen text recognition.") from exc
    try:
        payload = json.loads(result.stdout.decode("utf-8-sig"))
        if not isinstance(payload, dict):
            raise ValueError
    except (ValueError, UnicodeError) as exc:
        raise AnswerError("Could not run Windows OCR on this PC. Use Copied text mode.") from exc
    if error := payload.get("error"):
        raise AnswerError(error)
    question = payload.get("text", "").strip()
    if not question:
        raise AnswerError("No text found. Include the question and choices, and enlarge the text if needed.")
    return question


def looks_incomplete(question: str) -> bool:
    """Detect gaps in otherwise ordered lettered choices, a common Windows OCR failure."""
    labels = re.findall(r"(?mi)^[ \t]*([A-H])[.)][ \t]*\S", question)
    labels = [label.upper() for label in labels]
    if len(labels) < 2 or sorted(set(labels)) != labels:
        return False
    return labels != [chr(code) for code in range(ord("A"), ord(labels[-1]) + 1)]
