"""Read a screenshot in memory with the bundled Tesseract runtime."""

import ctypes as C
import os
from pathlib import Path
import struct
import sysconfig

from answers import AnswerError
from screen_ocr import function


RUNTIME = Path(__file__).resolve().with_name("ocr_runtime")
LIBRARIES = RUNTIME / "tesserocr.libs"
LANGUAGES = RUNTIME / "tessdata"


def available() -> bool:
    return sysconfig.get_platform() == "win-amd64" and (LANGUAGES / "eng.traineddata").is_file()


def read_tesseract(image: bytes) -> str:
    if not available():
        raise AnswerError("Local Tesseract needs 64-bit x86 Python and the full extracted ZIP. You can use Windows OCR instead.")
    try:
        with os.add_dll_directory(str(LIBRARIES)):
            tesseract = C.CDLL(str(next(LIBRARIES.glob("tesseract*.dll"))))
            leptonica = C.CDLL(str(next(LIBRARIES.glob("leptonica*.dll"))))
            return recognize(image, tesseract, leptonica)
    except (AttributeError, OSError, StopIteration) as exc:
        raise AnswerError("Could not load local Tesseract. Extract the whole ZIP again or select Windows OCR.") from exc


def dark_background(image: bytes, width: int, height: int) -> bool:
    offset, = struct.unpack_from("<I", image, 10)
    samples = [
        image[offset + (y * width + x) * 4 + 1]
        for y in range(0, height, max(1, height // 16))
        for x in range(0, width, max(1, width // 16))
    ]
    return sum(value < 128 for value in samples) > len(samples) * 0.75


def recognize(image, tesseract, leptonica) -> str:
    pointer, integer, string = C.c_void_p, C.c_int, C.c_char_p
    create = function(tesseract, "TessBaseAPICreate", [], pointer)
    init = function(tesseract, "TessBaseAPIInit3", [pointer, string, string], integer)
    delete = function(tesseract, "TessBaseAPIDelete", [pointer], None)
    set_psm = function(tesseract, "TessBaseAPISetPageSegMode", [pointer, integer], None)
    set_image = function(tesseract, "TessBaseAPISetImage2", [pointer, pointer], None)
    set_dpi = function(tesseract, "TessBaseAPISetSourceResolution", [pointer, integer], None)
    get_text = function(tesseract, "TessBaseAPIGetUTF8Text", [pointer], pointer)
    free_text = function(tesseract, "TessDeleteText", [pointer], None)
    read_bmp = function(leptonica, "pixReadMemBmp", [string, C.c_size_t], pointer)
    free_pix = function(leptonica, "pixDestroy", [C.POINTER(pointer)], None)
    grayscale = function(leptonica, "pixConvertTo8", [pointer, integer], pointer)
    invert = function(leptonica, "pixInvert", [pointer, pointer], pointer)
    scale_pix = function(leptonica, "pixScale", [pointer, C.c_float, C.c_float], pointer)

    engine = create()
    if not engine:
        raise AnswerError("Could not create the local OCR engine.")
    pixels = pointer()
    gray = pointer()
    scaled = pointer()
    text = None
    try:
        if init(engine, os.fsencode(str(LANGUAGES)), b"eng"):
            raise AnswerError("Tesseract could not load its English model. Extract the whole ZIP again.")
        pixels = pointer(read_bmp(image, len(image)))
        if not pixels:
            raise AnswerError("Tesseract could not read the captured image.")
        width, height = struct.unpack_from("<ii", image, 18)
        gray = pointer(grayscale(pixels, 0))
        if gray and dark_background(image, width, height):
            invert(gray, gray)
        if width * height <= 1_500_000 and max(width, height) <= 1600:
            scaled = pointer(scale_pix(gray or pixels, 2.0, 2.0))
        set_psm(engine, 6)  # The selected question is one text block.
        set_image(engine, scaled or gray or pixels)
        set_dpi(engine, 192 if scaled else 96)
        text = get_text(engine)
        question = C.string_at(text).decode("utf-8").strip() if text else ""
        if not question:
            raise AnswerError("No text found. Select the full question and its choices, or zoom in and try again.")
        return question
    finally:
        if text:
            free_text(text)
        delete(engine)
        if scaled:
            free_pix(C.byref(scaled))
        if gray:
            free_pix(C.byref(gray))
        if pixels:
            free_pix(C.byref(pixels))
