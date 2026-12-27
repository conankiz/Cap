import base64
import ctypes
import importlib.util
import json
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "desktop_export", Path(__file__).with_name("windows-desktop-export.py")
)
desktop = importlib.util.module_from_spec(spec)
spec.loader.exec_module(desktop)
require = desktop.require

user32 = ctypes.WinDLL("user32", use_last_error=True)
user32.SetProcessDPIAware()
TITLE = "Cap Screenshot Editor"
CALLOUT_TEXT = "Bấm vào đây để lưu"


class KeyboardInput(ctypes.Structure):
    _fields_ = [
        ("vk", wintypes.WORD),
        ("scan", wintypes.WORD),
        ("flags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("extra", ctypes.c_size_t),
    ]


class MouseInput(ctypes.Structure):
    _fields_ = [
        ("dx", wintypes.LONG),
        ("dy", wintypes.LONG),
        ("data", wintypes.DWORD),
        ("flags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("extra", ctypes.c_size_t),
    ]


class InputUnion(ctypes.Union):
    _fields_ = [("keyboard", KeyboardInput), ("mouse", MouseInput)]


class Input(ctypes.Structure):
    _fields_ = [("type", wintypes.DWORD), ("value", InputUnion)]


def send(event):
    sent = user32.SendInput(1, ctypes.byref(event), ctypes.sizeof(Input))
    require(sent == 1, f"SendInput failed: {ctypes.get_last_error()}")


def key(vk):
    for flags in (0, 2):
        event = Input(type=1)
        event.value.keyboard = KeyboardInput(vk=vk, flags=flags)
        send(event)
    time.sleep(0.6)


def type_text(text):
    for char in text:
        for flags in (4, 6):
            event = Input(type=1)
            event.value.keyboard = KeyboardInput(scan=ord(char), flags=flags)
            send(event)
        time.sleep(0.05)
    time.sleep(0.6)


def button(flags):
    event = Input(type=0)
    event.value.mouse = MouseInput(flags=flags)
    send(event)


def click(x, y):
    user32.SetCursorPos(int(x), int(y))
    time.sleep(0.3)
    button(2)
    button(4)
    time.sleep(1)


def drag(x1, y1, x2, y2):
    user32.SetCursorPos(int(x1), int(y1))
    time.sleep(0.3)
    button(2)
    for step in range(1, 9):
        time.sleep(0.08)
        user32.SetCursorPos(
            int(x1 + (x2 - x1) * step / 8), int(y1 + (y2 - y1) * step / 8)
        )
    time.sleep(0.2)
    button(4)
    time.sleep(1)


def show(name, source, ffmpeg, folder):
    """Prints a picture into the log as base64."""
    target = folder / f"{name}.jpg"
    subprocess.run(
        [ffmpeg, "-nostdin", "-v", "error", "-y", *source]
        + ["-frames:v", "1", "-vf", "scale='min(1440,iw)':-2", "-q:v", "5", target],
        check=True,
        timeout=60,
    )
    data = base64.b64encode(target.read_bytes()).decode()
    print(f"PICTURE {name} {len(data)}", flush=True)
    for index in range(0, len(data), 4000):
        print(f"PIC:{name}:{data[index : index + 4000]}")
    sys.stdout.flush()


def screen(name, ffmpeg, folder):
    show(name, ["-f", "gdigrab", "-i", "desktop"], ffmpeg, folder)


def wait_for(check, process, log, seconds, message):
    deadline = time.monotonic() + seconds
    while True:
        value = check()
        if value:
            return value
        require(process.poll() is None, f"Cap exited with code {process.returncode}")
        require(
            "panicked at" not in log.read_text(errors="replace"), "Cap reported a panic"
        )
        require(time.monotonic() < deadline, message)
        time.sleep(0.3)


def session(folder, exe, env, name, body, ffmpeg):
    log = folder / f"{name}.log"
    with log.open("xb") as stream:
        process = subprocess.Popen(
            [exe],
            env=env,
            cwd=folder,
            stdin=subprocess.DEVNULL,
            stdout=stream,
            stderr=subprocess.STDOUT,
        )
        try:
            return body(process, log)
        except Exception:
            screen(f"{name}-failed", ffmpeg, folder)
            print(log.read_text(errors="replace")[-6000:], file=sys.stderr)
            raise
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=15)


def annotations(bundle):
    config = bundle / "project-config.json"
    if not config.exists():
        return []
    try:
        return json.loads(config.read_text(encoding="utf-8")).get("annotations") or []
    except json.JSONDecodeError:
        return []


def kinds(bundle):
    return [(item.get("style") or {}).get("kind") for item in annotations(bundle)]


def main(exe, ffmpeg):
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        folder = Path(scratch).resolve()
        env = desktop.editor_env(folder)
        shots = folder / "data" / "screenshots"

        def capture(process, log):
            def found():
                for bundle in shots.glob("*.cap"):
                    if any(p.stat().st_size for p in bundle.glob("*.png")):
                        return bundle
                return None

            bundle = wait_for(found, process, log, 90, "No screenshot was saved")
            time.sleep(4)
            screen("captured", ffmpeg, folder)
            return bundle

        bundle = session(
            folder,
            exe,
            env | {"CAP_GPUI_AUTO_RECORD": "screenshot"},
            "capture",
            capture,
            ffmpeg,
        )
        print("Captured", [p.name for p in bundle.iterdir()], flush=True)
        original = next(bundle.glob("*.png"))
        show("original", ["-i", str(original)], ffmpeg, folder)

        def edit(process, log):
            window = wait_for(
                lambda: user32.FindWindowW(None, TITLE),
                process,
                log,
                90,
                "The screenshot editor did not open",
            )
            time.sleep(6)
            user32.MoveWindow(window, 0, 0, 1600, 900, True)
            user32.SetForegroundWindow(window)
            time.sleep(3)
            screen("editor", ffmpeg, folder)
            key(ord("N"))
            click(620, 560)
            type_text(CALLOUT_TEXT)
            screen("callout", ffmpeg, folder)
            key(0x1B)
            key(ord("S"))
            drag(950, 420, 1130, 580)
            key(ord("T"))
            click(560, 300)
            type_text("Tiếng Việt Arial")
            key(0x1B)
            time.sleep(3)
            screen("edited", ffmpeg, folder)
            wait_for(
                lambda: {"callout", "shape"} <= set(kinds(bundle)),
                process,
                log,
                20,
                f"The callout and the shape were not saved: {annotations(bundle)}",
            )

        session(
            folder,
            exe,
            env | {"CAP_GPUI_AUTO_SCREENSHOT_EDITOR": str(bundle)},
            "edit",
            edit,
            ffmpeg,
        )
        saved = annotations(bundle)
        print("Saved", json.dumps(saved, ensure_ascii=True), flush=True)
        require(
            any(item.get("text") == CALLOUT_TEXT for item in saved),
            "The callout text was not saved",
        )

        output = folder / "result.png"

        def export(process, log):
            wait_for(
                lambda: output.exists() and output.stat().st_size,
                process,
                log,
                90,
                "The edited screenshot was not exported",
            )
            time.sleep(4)
            user32.SetForegroundWindow(user32.FindWindowW(None, TITLE))
            time.sleep(1)
            screen("reopened", ffmpeg, folder)

        session(
            folder,
            exe,
            env
            | {
                "CAP_GPUI_AUTO_SCREENSHOT_EDITOR": str(bundle),
                "CAP_GPUI_AUTO_SCREENSHOT_EXPORT": str(output),
            },
            "export",
            export,
            ffmpeg,
        )
        show("exported", ["-i", str(output)], ffmpeg, folder)
        require(annotations(bundle) == saved, "Reopening changed the annotations")
        print("Captured, edited, saved, reopened and exported a screenshot.")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(strict=True), sys.argv[2])
