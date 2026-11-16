"""OCR through DeepSeek's hosted endpoint or the OCR-2 model in local vLLM."""

import base64
import http.client
import json
import struct
import uuid
from urllib.error import HTTPError, URLError
from urllib.request import Request, build_opener
import zlib

from answers import AnswerError, NoRedirect, decode_response, validate_deepseek_key


HOSTED_OCR_URL = "https://api.deepseek.com/v1/tools/ocr"
OCR2_MODEL = "deepseek-ai/DeepSeek-OCR-2"
OCR2_PORT = 8765


def capture_png(bmp: bytes) -> bytes:
    """Encode the capture module's bottom-up, 32-bit BMP without external packages."""
    offset, = struct.unpack_from("<I", bmp, 10)
    width, height = struct.unpack_from("<ii", bmp, 18)
    stride = width * 4
    row = bytearray(1 + width * 3)
    compressor = zlib.compressobj(level=3)
    compressed = bytearray()
    for start in range(offset + stride * (height - 1), offset - 1, -stride):
        bgra = bmp[start:start + stride]
        row[1::3], row[2::3], row[3::3] = bgra[2::4], bgra[1::4], bgra[0::4]
        compressed.extend(compressor.compress(row))
    compressed.extend(compressor.flush())

    def chunk(kind, data):
        crc = zlib.crc32(data, zlib.crc32(kind))
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", crc)

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", compressed) + chunk(b"IEND", b"")


def completed_text(result: dict, text: object, provider: str) -> str:
    if result.get("finish_reason") == "length":
        raise AnswerError(f"{provider} returned incomplete text. Select a smaller area and try again.")
    if not isinstance(text, str) or not text.strip():
        raise AnswerError(f"{provider} found no text. Select the full question and its choices.")
    return text.strip()


def hosted_text(bmp: bytes, api_key: str) -> str:
    validate_deepseek_key(api_key)
    boundary = "choice-overlay-" + uuid.uuid4().hex
    marker = f"--{boundary}\r\n".encode("ascii")
    body = b"".join((
        marker, b'Content-Disposition: form-data; name="purpose"\r\n\r\ntext_recognition\r\n',
        marker, b'Content-Disposition: form-data; name="file"; filename="capture.png"\r\n',
        b"Content-Type: image/png\r\n\r\n", capture_png(bmp), f"\r\n--{boundary}--\r\n".encode("ascii"),
    ))
    request = Request(HOSTED_OCR_URL, data=body, method="POST", headers={
        "Authorization": f"Bearer {api_key}",
        "Content-Type": f"multipart/form-data; boundary={boundary}",
    })
    try:
        with build_opener(NoRedirect()).open(request, timeout=45) as response:
            result = decode_response(response)
    except HTTPError as exc:
        messages = {
            400: "DeepSeek OCR could not read the image. Try a smaller screen area.",
            401: "DeepSeek OCR rejected the API key. Check it in setup.",
            402: "DeepSeek OCR reports insufficient API balance.",
            403: "This key or network does not have access to DeepSeek OCR.",
            429: "DeepSeek OCR is busy for this account. Try again shortly.",
        }
        with exc:
            raise AnswerError(messages.get(exc.code, f"DeepSeek OCR failed (HTTP {exc.code}).")) from exc
    except (URLError, OSError, http.client.HTTPException) as exc:
        raise AnswerError("Could not complete the DeepSeek OCR request. Check the connection or select a local OCR option.") from exc

    if error := result.get("error"):
        if isinstance(error, dict) and error.get("code") == "gateway_timeout_error":
            raise AnswerError("DeepSeek OCR timed out. Try a smaller screen area.")
        raise AnswerError("DeepSeek OCR could not process the capture. Try a smaller area or select a local OCR option.")
    try:
        (page,) = result["pages"]
        text = page["text"]
        if not isinstance(page, dict):
            raise TypeError
    except (KeyError, TypeError, ValueError) as exc:
        raise AnswerError("DeepSeek OCR returned an unexpected response.") from exc
    return completed_text(page, text, "DeepSeek OCR")


def local_ocr2_text(bmp: bytes) -> str:
    image_url = "data:image/png;base64," + base64.b64encode(capture_png(bmp)).decode("ascii")
    body = json.dumps({
        "model": OCR2_MODEL,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "image_url", "image_url": {"url": image_url}},
                {"type": "text", "text": "Free OCR."},
            ],
        }],
        "temperature": 0,
        "max_tokens": 2048,
        "stream": False,
    }).encode("utf-8")
    connection = http.client.HTTPConnection("127.0.0.1", OCR2_PORT, timeout=120)
    try:
        connection.request("POST", "/v1/chat/completions", body, {"Content-Type": "application/json"})
        with connection.getresponse() as response:
            if response.status != 200:
                raise AnswerError(
                    f"Local OCR-2 failed (HTTP {response.status}). Check the model name and chat template in the README."
                )
            result = decode_response(response)
    except (OSError, http.client.HTTPException) as exc:
        raise AnswerError(f"Local OCR-2 is unavailable on port {OCR2_PORT}. Start the vLLM server described in the README.") from exc
    finally:
        connection.close()
    try:
        choice = result["choices"][0]
        text = choice["message"]["content"]
    except (KeyError, IndexError, TypeError) as exc:
        raise AnswerError("Local OCR-2 returned an unexpected response.") from exc
    return completed_text(choice, text, "Local OCR-2")
