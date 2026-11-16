"""Scroll the window under the pointer without moving focus to the overlay."""

import ctypes
from ctypes import wintypes
import time

HRESULT = ctypes.c_long
ULONG = ctypes.c_ulong

user32 = ctypes.WinDLL("user32", use_last_error=True)
ole32 = ctypes.WinDLL("ole32", use_last_error=True)

VK_CONTROL = 0x11
VK_SHIFT = 0x10
WM_MOUSEWHEEL = 0x020A
WHEEL_DELTA = 120

CLSID_CUIAUTOMATION = "{FF48DBA4-60EF-4201-AA87-54103EEF594E}"
IID_IUIAUTOMATION = "{30CBE57D-D9D0-452A-AB13-7AC5AC4825EE}"
UIA_SCROLL_PATTERN_ID = 10004
UIA_LARGE_DECREMENT = 0
UIA_LARGE_INCREMENT = 3
UIA_NO_AMOUNT = 2
UIA_GET_CURRENT_PATTERN = 16
UIA_CONTROL_VIEW_WALKER = 14
UIA_WALKER_PARENT = 3
UIA_SCROLL = 3
UIA_VERTICALLY_SCROLLABLE = 10
COM_RELEASE = 2
ANCESTOR_LIMIT = 12
WHEEL_NOTCHES = 6


class GUID(ctypes.Structure):
    _fields_ = [
        ("data1", wintypes.DWORD),
        ("data2", wintypes.WORD),
        ("data3", wintypes.WORD),
        ("data4", ctypes.c_ubyte * 8),
    ]


ole32.CLSIDFromString.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(GUID)]
ole32.CLSIDFromString.restype = HRESULT
ole32.CoInitialize.argtypes = [ctypes.c_void_p]
ole32.CoInitialize.restype = HRESULT
ole32.CoUninitialize.argtypes = []
ole32.CoUninitialize.restype = None
ole32.CoCreateInstance.argtypes = [
    ctypes.POINTER(GUID), ctypes.c_void_p, wintypes.DWORD,
    ctypes.POINTER(GUID), ctypes.POINTER(ctypes.c_void_p),
]
ole32.CoCreateInstance.restype = HRESULT

user32.GetCursorPos.argtypes = [ctypes.POINTER(wintypes.POINT)]
user32.GetCursorPos.restype = wintypes.BOOL
user32.WindowFromPoint.argtypes = [wintypes.POINT]
user32.WindowFromPoint.restype = wintypes.HWND
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.GetAsyncKeyState.argtypes = [ctypes.c_int]
user32.GetAsyncKeyState.restype = ctypes.c_short


def _identifier(text):
    value = GUID()
    if ole32.CLSIDFromString(text, ctypes.byref(value)) < 0:
        raise OSError("Could not read an automation identifier.")
    return value


def _invoke(pointer, index, result, argument_types, *arguments):
    table = ctypes.cast(pointer, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    prototype = ctypes.WINFUNCTYPE(result, ctypes.c_void_p, *argument_types)
    return prototype(table[index])(pointer, *arguments)


def _release(pointer):
    _invoke(pointer, COM_RELEASE, ULONG, [])


def _scroll_pattern(element, direction):
    pattern = ctypes.c_void_p()
    if _invoke(
        element, UIA_GET_CURRENT_PATTERN, HRESULT,
        [ctypes.c_int, ctypes.POINTER(ctypes.c_void_p)], UIA_SCROLL_PATTERN_ID, ctypes.byref(pattern),
    ) < 0 or not pattern:
        return False
    try:
        scrollable = wintypes.BOOL()
        if _invoke(
            pattern, UIA_VERTICALLY_SCROLLABLE, HRESULT,
            [ctypes.POINTER(wintypes.BOOL)], ctypes.byref(scrollable),
        ) < 0 or not scrollable.value:
            return False
        amount = UIA_LARGE_DECREMENT if direction < 0 else UIA_LARGE_INCREMENT
        return _invoke(pattern, UIA_SCROLL, HRESULT, [ctypes.c_int, ctypes.c_int], UIA_NO_AMOUNT, amount) >= 0
    finally:
        _release(pattern)


def _automation_scroll(direction):
    """Ask the accessibility scroll pattern of the element under the pointer."""
    point = wintypes.POINT()
    if not user32.GetCursorPos(ctypes.byref(point)):
        return False
    automation = ctypes.c_void_p()
    class_id = _identifier(CLSID_CUIAUTOMATION)
    interface_id = _identifier(IID_IUIAUTOMATION)
    if ole32.CoCreateInstance(
        ctypes.byref(class_id), None, 1, ctypes.byref(interface_id), ctypes.byref(automation),
    ) < 0 or not automation:
        return False
    walker = ctypes.c_void_p()
    element = ctypes.c_void_p()
    held = []
    try:
        if _invoke(
            automation, UIA_CONTROL_VIEW_WALKER, HRESULT,
            [ctypes.POINTER(ctypes.c_void_p)], ctypes.byref(walker),
        ) < 0:
            return False
        if _invoke(
            automation, 7, HRESULT, [wintypes.POINT, ctypes.POINTER(ctypes.c_void_p)], point, ctypes.byref(element),
        ) < 0 or not element:
            return False
        current = element
        for _ in range(ANCESTOR_LIMIT):
            if not current:
                break
            held.append(current)
            if _scroll_pattern(current, direction):
                return True
            parent = ctypes.c_void_p()
            if _invoke(
                walker, UIA_WALKER_PARENT, HRESULT,
                [ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)], current, ctypes.byref(parent),
            ) < 0 or not parent:
                break
            current = parent
        return False
    finally:
        for item in held:
            _release(item)
        if walker:
            _release(walker)
        _release(automation)


def _modifiers_released(timeout):
    """Wait for the hotkey modifiers, so a synthetic wheel is not read as zoom."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not (user32.GetAsyncKeyState(VK_CONTROL) & 0x8000) and not (
            user32.GetAsyncKeyState(VK_SHIFT) & 0x8000
        ):
            return True
        time.sleep(0.04)
    return False


def _wheel_scroll(direction):
    point = wintypes.POINT()
    if not user32.GetCursorPos(ctypes.byref(point)):
        return False
    target = user32.WindowFromPoint(point)
    if not target:
        return False
    delta = -direction * WHEEL_NOTCHES * WHEEL_DELTA
    wparam = (delta & 0xFFFF) << 16
    lparam = ((point.y & 0xFFFF) << 16) | (point.x & 0xFFFF)
    return bool(user32.PostMessageW(target, WM_MOUSEWHEEL, wparam, lparam))


def scroll_page(direction):
    """Scroll one page under the pointer. Returns the method used, or None."""
    if ole32.CoInitialize(None) < 0:
        return None
    try:
        if _automation_scroll(direction):
            return "automation"
    finally:
        ole32.CoUninitialize()
    if not _modifiers_released(1.5):
        return None
    return "wheel" if _wheel_scroll(direction) else None
