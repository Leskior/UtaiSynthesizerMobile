"""Temporary Windows UI broker. `start` requests UAC; other commands reuse it.

Python standard library only. Run without arguments to start the broker.
"""

import argparse
import csv
import ctypes as C
from ctypes import wintypes as W
import hmac
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import struct
import subprocess
import sys
import time
from urllib.error import HTTPError
from urllib.request import Request, ProxyHandler, build_opener
import zlib


STATE_DIR = Path(os.environ.get("LOCALAPPDATA", ".")) / "UtaiSynthesizer" / "desktop-control"
STATE_FILE = STATE_DIR / "session.json"
IDLE_SECONDS = 30 * 60
MAX_SECONDS = 4 * 60 * 60
u = C.WinDLL("user32", use_last_error=True)
g = C.WinDLL("gdi32", use_last_error=True)
shell = C.WinDLL("shell32", use_last_error=True)


def api(dll, name, result, *arguments):
    fn = getattr(dll, name)
    fn.restype, fn.argtypes = result, arguments
    return fn


api(u, "SetProcessDpiAwarenessContext", W.BOOL, W.HANDLE)(C.c_void_p(-4))
api(u, "GetForegroundWindow", W.HWND)
api(u, "GetWindowRect", W.BOOL, W.HWND, C.POINTER(W.RECT))
api(u, "IsWindow", W.BOOL, W.HWND)
api(u, "IsWindowVisible", W.BOOL, W.HWND)
api(u, "IsIconic", W.BOOL, W.HWND)
api(u, "ShowWindow", W.BOOL, W.HWND, C.c_int)
api(u, "SetForegroundWindow", W.BOOL, W.HWND)
api(u, "GetWindowTextLengthW", C.c_int, W.HWND)
api(u, "GetWindowTextW", C.c_int, W.HWND, W.LPWSTR, C.c_int)
api(u, "GetWindowThreadProcessId", W.DWORD, W.HWND, C.POINTER(W.DWORD))
api(u, "SetCursorPos", W.BOOL, C.c_int, C.c_int)
api(u, "MapVirtualKeyW", W.UINT, W.UINT, W.UINT)
api(u, "GetDC", W.HDC, W.HWND)
api(u, "ReleaseDC", C.c_int, W.HWND, W.HDC)
api(u, "GetSystemMetrics", C.c_int, C.c_int)
api(g, "CreateCompatibleDC", W.HDC, W.HDC)
api(g, "CreateCompatibleBitmap", W.HBITMAP, W.HDC, C.c_int, C.c_int)
api(g, "SelectObject", W.HGDIOBJ, W.HDC, W.HGDIOBJ)
api(g, "BitBlt", W.BOOL, W.HDC, C.c_int, C.c_int, C.c_int, C.c_int,
    W.HDC, C.c_int, C.c_int, W.DWORD)
api(g, "DeleteObject", W.BOOL, W.HGDIOBJ)
api(g, "DeleteDC", W.BOOL, W.HDC)
api(shell, "IsUserAnAdmin", W.BOOL)
api(shell, "ShellExecuteW", C.c_void_p, W.HWND, W.LPCWSTR, W.LPCWSTR,
    W.LPCWSTR, W.LPCWSTR, C.c_int)


class Mouse(C.Structure):
    _fields_ = [("dx", W.LONG), ("dy", W.LONG), ("mouseData", W.DWORD),
                ("dwFlags", W.DWORD), ("time", W.DWORD), ("dwExtraInfo", C.c_size_t)]


class Keyboard(C.Structure):
    _fields_ = [("wVk", W.WORD), ("wScan", W.WORD), ("dwFlags", W.DWORD),
                ("time", W.DWORD), ("dwExtraInfo", C.c_size_t)]


class InputUnion(C.Union):
    _fields_ = [("mi", Mouse), ("ki", Keyboard)]


class Input(C.Structure):
    _anonymous_ = ("data",)
    _fields_ = [("type", W.DWORD), ("data", InputUnion)]


api(u, "SendInput", W.UINT, W.UINT, C.POINTER(Input), C.c_int)


def send(inputs):
    batch = (Input * len(inputs))(*inputs)
    if u.SendInput(len(batch), batch, C.sizeof(Input)) != len(batch):
        raise RuntimeError("Windows rejected input; check the foreground window and integrity level")


def key_input(vk=0, scan=0, flags=0):
    # Qt/Android forwarding uses the physical scan code as well as the VK code.
    if vk and not scan:
        scan = u.MapVirtualKeyW(vk, 0)
        if vk in (0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E):
            flags |= 1  # KEYEVENTF_EXTENDEDKEY
    return Input(type=1, ki=Keyboard(vk, scan, flags, 0, 0))


def rect(hwnd):
    value = W.RECT()
    if not u.IsWindow(hwnd) or not u.GetWindowRect(hwnd, C.byref(value)):
        raise ValueError("Window no longer exists")
    return value.left, value.top, value.right - value.left, value.bottom - value.top


def focus(hwnd):
    if not u.IsWindow(hwnd) or not u.IsWindowVisible(hwnd):
        raise ValueError("Target must be an existing visible window")
    if u.IsIconic(hwnd):
        u.ShowWindow(hwnd, 9)
    if u.GetForegroundWindow() != hwnd:
        # A real Alt key event allows the foreground transition under Windows rules.
        send([key_input(0x12), key_input(0x12, flags=2)])
        u.SetForegroundWindow(hwnd)
        time.sleep(0.15)
    if u.GetForegroundWindow() != hwnd:
        raise RuntimeError("Could not focus target; no click or text was sent")
    return {"hwnd": hex(hwnd), "rect": rect(hwnd)}


def windows(title):
    rows = []
    callback_type = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)

    def visit(hwnd, _):
        if u.IsWindowVisible(hwnd):
            text = C.create_unicode_buffer(u.GetWindowTextLengthW(hwnd) + 1)
            u.GetWindowTextW(hwnd, text, len(text))
            if text.value and title.lower() in text.value.lower():
                pid = W.DWORD()
                u.GetWindowThreadProcessId(hwnd, C.byref(pid))
                rows.append({"hwnd": hex(hwnd), "pid": pid.value,
                             "title": text.value, "rect": rect(hwnd)})
        return True

    api(u, "EnumWindows", W.BOOL, callback_type, W.LPARAM)(callback_type(visit), 0)
    return rows


def screenshot(hwnd):
    x, y, width, height = rect(hwnd)
    # Capture only the visible portion of the requested window, in physical pixels.
    left, top = u.GetSystemMetrics(76), u.GetSystemMetrics(77)
    right, bottom = left + u.GetSystemMetrics(78), top + u.GetSystemMetrics(79)
    x2, y2 = min(x + width, right), min(y + height, bottom)
    x, y = max(x, left), max(y, top)
    width, height = x2 - x, y2 - y
    if width <= 0 or height <= 0 or width * height > 40_000_000:
        raise ValueError("Window is off-screen or capture is too large")

    class BitmapInfo(C.Structure):
        _fields_ = [("size", W.DWORD), ("width", W.LONG), ("height", W.LONG),
                    ("planes", W.WORD), ("bits", W.WORD), ("compression", W.DWORD),
                    ("imageSize", W.DWORD), ("xppm", W.LONG), ("yppm", W.LONG),
                    ("used", W.DWORD), ("important", W.DWORD)]

    api(g, "GetDIBits", C.c_int, W.HDC, W.HBITMAP, W.UINT, W.UINT,
        C.c_void_p, C.POINTER(BitmapInfo), W.UINT)
    screen = u.GetDC(0)
    memory = g.CreateCompatibleDC(screen)
    bitmap = g.CreateCompatibleBitmap(screen, width, height)
    previous = g.SelectObject(memory, bitmap)
    try:
        if not g.BitBlt(memory, 0, 0, width, height, screen, x, y, 0x00CC0020):
            raise C.WinError(C.get_last_error())
        g.SelectObject(memory, previous)
        info = BitmapInfo(size=C.sizeof(BitmapInfo), width=width, height=-height,
                          planes=1, bits=32)
        pixels = C.create_string_buffer(width * height * 4)
        if g.GetDIBits(memory, bitmap, 0, height, pixels, C.byref(info), 0) != height:
            raise RuntimeError("Could not read screenshot pixels")
    finally:
        g.DeleteObject(bitmap)
        g.DeleteDC(memory)
        u.ReleaseDC(0, screen)
    bgra = pixels.raw
    rgb = bytearray(width * height * 3)
    rgb[0::3], rgb[1::3], rgb[2::3] = bgra[2::4], bgra[1::4], bgra[0::4]
    rows = b"".join(b"\0" + rgb[row * width * 3:(row + 1) * width * 3]
                    for row in range(height))

    def chunk(kind, payload):
        data = kind + payload
        return struct.pack(">I", len(payload)) + data + struct.pack(">I", zlib.crc32(data))

    png = (b"\x89PNG\r\n\x1a\n"
           + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
    path = STATE_DIR / ("shot-" + secrets.token_hex(6) + ".png")
    path.write_bytes(png)
    return {"path": str(path), "screen_rect": [x, y, width, height]}


KEYS = {"CTRL": 0x11, "ALT": 0x12, "SHIFT": 0x10, "ENTER": 0x0D,
        "ESC": 0x1B, "TAB": 9, "SPACE": 0x20, "BACKSPACE": 8,
        "DELETE": 0x2E, "LEFT": 0x25, "UP": 0x26, "RIGHT": 0x27,
        "DOWN": 0x28, "HOME": 0x24, "END": 0x23}


def perform(request):
    action = request.get("action")
    if action == "status":
        return {"pid": os.getpid(), "elevated": bool(shell.IsUserAnAdmin()),
                "idle_timeout_seconds": IDLE_SECONDS, "max_lifetime_seconds": MAX_SECONDS}
    if action == "windows":
        return windows(str(request.get("title", "")))
    if action == "stop":
        return {"stopped": True}
    if action not in {"focus", "screenshot", "click", "doubleclick", "key", "text"}:
        raise ValueError("Unsupported action")
    hwnd = int(str(request["hwnd"]), 0)
    if action == "screenshot":
        return screenshot(hwnd)
    result = focus(hwnd)
    if action in {"click", "doubleclick"}:
        x, y = int(request["x"]), int(request["y"])
        left, top, width, height = rect(hwnd)
        if not (0 <= x < width and 0 <= y < height):
            raise ValueError("Click must be inside the target window")
        px, py = left + x, top + y
        # Verify that an overlapping window will not receive the click instead.
        api(u, "WindowFromPoint", W.HWND, W.POINT)
        api(u, "GetAncestor", W.HWND, W.HWND, W.UINT)
        target = u.WindowFromPoint(W.POINT(px, py))
        if u.GetAncestor(target, 2) != hwnd:
            raise ValueError("Click point is covered by another window")
        if not u.SetCursorPos(px, py):
            raise C.WinError(C.get_last_error())
        for _ in range(2 if action == "doubleclick" else 1):
            send([Input(type=0, mi=Mouse(dwFlags=2)), Input(type=0, mi=Mouse(dwFlags=4))])
            time.sleep(0.06)
        result["screen_point"] = [px, py]
    elif action == "key":
        codes = []
        for name in request["keys"].upper().split("+"):
            if name in KEYS:
                codes.append(KEYS[name])
            elif len(name) == 1 and name.isascii() and name.isalnum():
                codes.append(ord(name))
            else:
                raise ValueError("Unsupported key: " + name)
        send([key_input(vk) for vk in codes] + [key_input(vk, flags=2) for vk in reversed(codes)])
    elif action == "text":
        text = request["text"]
        if not isinstance(text, str) or len(text) > 4096:
            raise ValueError("Text must be a string of at most 4096 characters")
        encoded = text.encode("utf-16le")
        for (unit,) in struct.iter_unpack("<H", encoded):
            send([key_input(scan=unit, flags=4), key_input(scan=unit, flags=6)])
    return result


def call(payload):
    session = json.loads(STATE_FILE.read_text(encoding="utf-8"))
    port = int(session["port"])
    if not 1 <= port <= 65535:
        raise ValueError("Invalid session port")
    request = Request("http://127.0.0.1:%d/command" % port,
                      data=json.dumps(payload).encode("utf-8"), method="POST",
                      headers={"Authorization": "Bearer " + session["token"],
                               "Content-Type": "application/json"})
    try:
        with build_opener(ProxyHandler({})).open(request, timeout=10) as response:
            return json.load(response)
    except HTTPError as error:
        raise RuntimeError(error.read().decode("utf-8")) from None


def serve():
    if not shell.IsUserAnAdmin():
        raise RuntimeError("Worker must be elevated using the start command")
    STATE_DIR.mkdir(parents=True, exist_ok=True)
    # Grant only this Windows user and SYSTEM access to the session token and captures.
    output = subprocess.check_output(["whoami.exe", "/user", "/fo", "csv", "/nh"],
                                     creationflags=subprocess.CREATE_NO_WINDOW)
    sid = next(csv.reader([output.decode(errors="replace").strip()]))[1]
    subprocess.run(["icacls.exe", str(STATE_DIR), "/inheritance:r", "/grant:r",
                    "*" + sid + ":(OI)(CI)F", "*S-1-5-18:(OI)(CI)F"],
                   check=True, capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
    token = secrets.token_urlsafe(32)

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            authorized = hmac.compare_digest(self.headers.get("Authorization", ""), "Bearer " + token)
            if self.path != "/command" or not authorized:
                self.send_error(403)
                return
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= 65536:
                    raise ValueError("Invalid request size")
                request = json.loads(self.rfile.read(length))
                result = perform(request)
                server.last_action = time.monotonic()
                if request.get("action") == "stop":
                    server.stopping = True
                payload, status = {"ok": True, "result": result}, 200
                # Keep action metadata, never typed text, credentials, or window titles.
                with (STATE_DIR / "actions.jsonl").open("a", encoding="utf-8") as log:
                    log.write(json.dumps({"time": time.time(), "action": request["action"],
                                          "hwnd": request.get("hwnd")}) + "\n")
            except Exception as error:
                payload, status = {"ok": False, "error": str(error)}, 400
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def setup(self):
            super().setup()
            self.connection.settimeout(5)

        def log_message(self, *_):
            pass

    server = HTTPServer(("127.0.0.1", 0), Handler)
    server.timeout, server.stopping = 1, False
    server.last_action = started = time.monotonic()
    metadata = {"port": server.server_port, "token": token, "pid": os.getpid()}
    temp = STATE_FILE.with_suffix(".tmp")
    temp.write_text(json.dumps(metadata), encoding="utf-8")
    temp.replace(STATE_FILE)
    try:
        while (not server.stopping and time.monotonic() - started < MAX_SECONDS
               and time.monotonic() - server.last_action < IDLE_SECONDS):
            server.handle_request()
    finally:
        server.server_close()
        if STATE_FILE.exists() and json.loads(STATE_FILE.read_text())["token"] == token:
            STATE_FILE.unlink()


def start():
    try:
        return call({"action": "status"})
    except (OSError, ValueError, RuntimeError):
        pass
    executable = Path(sys.executable).with_name("pythonw.exe")
    if not executable.exists():
        executable = Path(sys.executable)
    args = subprocess.list2cmdline([str(Path(__file__).resolve()), "_serve"])
    result = shell.ShellExecuteW(None, "runas", str(executable), args, str(Path(__file__).parent), 0)
    if not result or result <= 32:
        raise RuntimeError("UAC was cancelled or the worker could not start (code %s)" % result)
    # The UAC consent dialog belongs to Windows; the user handles it personally.
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        try:
            return call({"action": "status"})
        except (OSError, ValueError, RuntimeError):
            time.sleep(0.3)
    raise RuntimeError("Worker startup timed out; see desktop-control/startup-error.log")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", nargs="?", default="start", choices=[
        "start", "status", "windows", "focus", "screenshot", "click", "doubleclick",
        "key", "text", "stop", "_serve"])
    parser.add_argument("--hwnd", help="window handle from windows, e.g. 0x12345")
    parser.add_argument("--title", default="")
    parser.add_argument("--x", type=int, help="physical pixels relative to window left")
    parser.add_argument("--y", type=int, help="physical pixels relative to window top")
    parser.add_argument("--keys", help="e.g. CTRL+O or ESC")
    parser.add_argument("--text")
    args = vars(parser.parse_args())
    if args["action"] == "_serve":
        try:
            serve()
        except Exception:
            import traceback
            STATE_DIR.mkdir(parents=True, exist_ok=True)
            (STATE_DIR / "startup-error.log").write_text(traceback.format_exc(), encoding="utf-8")
            raise
        return
    result = start() if args["action"] == "start" else call(args)
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    if sys.stdout is not None:
        sys.stdout.reconfigure(encoding="utf-8")
    try:
        main()
    except Exception as error:
        if sys.stderr is not None:
            print(str(error), file=sys.stderr)
        sys.exit(1)
