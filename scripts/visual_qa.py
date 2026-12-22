#!/usr/bin/env python3
"""Repeatable Linux desktop capture for visual QA.

Runs the built OpenFader Linux bundle on an isolated Xvfb display with its own
HOME/XDG state, optionally enters the offline mixer, resizes the window and
writes one cropped PNG per requested size. This is a capture tool, not a test
suite: a person must still inspect the images against the visual standards in
AGENTS.md.

With --mixer MODEL the app talks to the simulated X Air console from
scripts/mixer-lab instead of the offline mixer. Discovery reaches every mixer on
the network, so this mode only runs inside an isolated network namespace.

Requirements: Xvfb, xdotool, scrot, dbus-run-session and a built Linux bundle.
Use --build to build the native host and the Flutter bundle first.
"""
import argparse
import json
import os
import re
import shlex
import shutil
import signal
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_BUNDLE = ROOT / "app" / "build" / "linux" / "x64" / "debug" / "bundle"
DEFAULT_SIZES = "1280x800,1024x768"
DEFAULT_OUT = Path("/tmp/openfader-visual-qa")


def fail(message):
    print(f"visual_qa: {message}", file=sys.stderr)
    return 1


def parse_sizes(value):
    sizes = []
    for raw in value.split(","):
        raw = raw.strip()
        if not raw:
            continue
        match = re.fullmatch(r"(\d+)x(\d+)", raw)
        if not match:
            raise argparse.ArgumentTypeError(
                f"invalid size {raw!r}; use WIDTHxHEIGHT, e.g. 900x640"
            )
        width, height = (int(match.group(1)), int(match.group(2)))
        if width < 480 or height < 480:
            raise argparse.ArgumentTypeError(
                f"size {raw!r} is too small for a useful desktop capture"
            )
        sizes.append((width, height))
    if not sizes:
        raise argparse.ArgumentTypeError("provide at least one WIDTHxHEIGHT")
    return sizes


def find_flutter():
    candidate = os.environ.get("FLUTTER") or shutil.which("flutter")
    if not candidate:
        raise SystemExit(
            "visual_qa: Flutter is not on PATH; set FLUTTER=/path/to/flutter"
        )
    return candidate


def build(bundle):
    """Build the native host and Linux bundle with the engine next to the app."""
    env = os.environ.copy()
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "-p",
            "openfader-serve",
            "-p",
            "openfader-cli",
            "-p",
            "openfader-audio",
        ],
        cwd=ROOT,
        env=env,
        check=True,
    )
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=ROOT,
        text=True,
    )
    env["CARGO_TARGET_DIR"] = json.loads(metadata)["target_directory"]
    flutter = find_flutter()
    subprocess.run(
        [flutter, "build", "linux", "--debug"],
        cwd=ROOT / "app",
        env=env,
        check=True,
    )
    if not (bundle / "openfader").exists():
        raise SystemExit(f"visual_qa: build did not create {bundle / 'openfader'}")


def tools_available():
    missing = [
        name
        for name in ("Xvfb", "xdotool", "scrot", "dbus-run-session")
        if shutil.which(name) is None
    ]
    if missing:
        raise SystemExit(
            "visual_qa: missing required tools: " + ", ".join(missing)
        )


def free_display():
    for number in range(99, 200):
        if not Path(f"/tmp/.X11-unix/X{number}").exists():
            return number
    raise SystemExit("visual_qa: no free X display between :99 and :199")


def window_geometry(display, window_id):
    out = subprocess.check_output(
        ["xdotool", "getwindowgeometry", "--shell", str(window_id)],
        env={"DISPLAY": display},
        text=True,
    )
    values = dict(
        line.split("=", 1) for line in out.splitlines() if "=" in line
    )
    return {
        "x": int(values.get("X", 0)),
        "y": int(values.get("Y", 0)),
        "width": int(values.get("WIDTH", 0)),
        "height": int(values.get("HEIGHT", 0)),
    }


def find_window(display, timeout):
    deadline = time.time() + timeout
    while time.time() < deadline:
        proc = subprocess.run(
            ["xdotool", "search", "--name", "OpenFader"],
            env={"DISPLAY": display},
            capture_output=True,
            text=True,
        )
        for line in proc.stdout.splitlines():
            try:
                window_id = int(line)
            except ValueError:
                continue
            geometry = window_geometry(display, window_id)
            if geometry["width"] >= 480 and geometry["height"] >= 480:
                return window_id, geometry
        time.sleep(0.2)
    return None, None


def capture(display, window_id, path, attempts=3):
    geometry = window_geometry(display, window_id)
    area = "{x},{y},{width},{height}".format(**geometry)
    for attempt in range(attempts):
        subprocess.run(
            ["scrot", "-o", "-a", area, str(path)],
            env={"DISPLAY": display},
            check=True,
        )
        # A resize can briefly leave the GL surface blank; a real screen is
        # larger than the few-KB PNG that a black surface produces.
        if path.stat().st_size >= 6000 or attempt == attempts - 1:
            break
        time.sleep(0.6)
    return geometry


def resize(display, window_id, size, settle):
    subprocess.run(
        ["xdotool", "windowsize", "--sync", str(window_id), *map(str, size)],
        env={"DISPLAY": display},
        check=True,
    )
    time.sleep(settle)


def click(display, window_id, x, y):
    subprocess.run(
        [
            "xdotool",
            "mousemove",
            "--window",
            str(window_id),
            str(x),
            str(y),
            "click",
            "1",
        ],
        env={"DISPLAY": display},
        check=True,
    )


def park_mouse(display, x, y):
    """Move the pointer off the window so hover tooltips stay out of captures."""
    subprocess.run(
        ["xdotool", "mousemove", str(x), str(y)],
        env={"DISPLAY": display},
        check=True,
    )


def drag(display, window_id, points, duration=0.6, rate=60, hold=0.0):
    """Press at the first (x, y), move through the rest and release."""
    env = {"DISPLAY": display}

    def move(x, y, *more):
        subprocess.run(
            ["xdotool", "mousemove", "--window", str(window_id),
             str(round(x)), str(round(y)), *more],
            env=env,
            check=True,
        )

    move(*points[0], "mousedown", "1")
    steps = max(1, round(duration * rate / (len(points) - 1)))
    start = time.monotonic()
    count = 0
    for (x0, y0), (x1, y1) in zip(points, points[1:]):
        for step in range(1, steps + 1):
            move(x0 + (x1 - x0) * step / steps, y0 + (y1 - y0) * step / steps)
            count += 1
            time.sleep(max(0, start + count / rate - time.monotonic()))
    time.sleep(hold)
    subprocess.run(["xdotool", "mouseup", "1"], env=env, check=True)


class Mixer:
    """The simulated console, with OSC access that does not go through the app."""

    def __init__(self, model, out):
        if not os.environ.get("OPENFADER_LAB_ISOLATED"):
            raise SystemExit(
                "visual_qa: --mixer needs an isolated network namespace; "
                "see scripts/mixer-lab/README.md"
            )
        sys.path.insert(0, str(ROOT / "scripts" / "mixer-lab"))
        import lab

        if model not in lab.MATRIX["fixtures"] or not lab.simulated(model):
            raise SystemExit(f"visual_qa: no simulated X Air model {model!r}")
        if not lab.XAIRSIM.is_dir():
            raise SystemExit("visual_qa: run lab.py setup xairsim first")
        lab.verify_source(lab.XAIRSIM, lab.MATRIX["xairsim_commit"])
        self.lab = lab
        self.model = model
        self.log = out / "mixer.log"
        command, self.env, self.ready = lab.emulator_command(model)
        # Keep changes across a stop and start, and answer broadcasts.
        at = command.index("--no-load")
        command[at:at + 1] = ["--state", str(out / "mixer.json")]
        command[command.index("--host") + 1] = "0.0.0.0"
        self.command = command
        (out / "mixer.json").unlink(missing_ok=True)
        self.process = None
        self.start()

    def start(self):
        with self.log.open("w") as log:
            self.process = subprocess.Popen(
                list(map(str, self.command)),
                env={**os.environ, **self.env},
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        self.lab.wait_ready(
            self.process, lambda: self.ready in self.log.read_text(), "mixer"
        )

    def stop(self):
        if self.process.poll() is None:
            self.process.terminate()
            self.process.wait(timeout=10)

    @staticmethod
    def _text(value):
        raw = value.encode() + b"\0"
        return raw + b"\0" * (-len(raw) % 4)

    def send(self, sock, address, values=()):
        tags, data = ",", b""
        for value in values:
            if isinstance(value, int):
                tags, data = tags + "i", data + struct.pack(">i", value)
            elif isinstance(value, float):
                tags, data = tags + "f", data + struct.pack(">f", value)
            else:
                tags, data = tags + "s", data + self._text(value)
        sock.sendto(
            self._text(address) + self._text(tags) + data, ("127.0.0.1", 10024)
        )

    def read(self, address):
        for _ in range(3):
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
                sock.settimeout(1)
                self.send(sock, address)
                try:
                    return self.decode(sock.recv(65536))[1]
                except socket.timeout:
                    continue
        return None

    def write(self, address, *values):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            self.send(sock, address, values)

    @staticmethod
    def decode(raw):
        def text(at):
            end = raw.index(b"\0", at)
            return raw[at:end].decode("utf-8", "replace"), (end + 4) & ~3

        address, at = text(0)
        tags, at = text(at) if at < len(raw) else (",", at)
        values = []
        for tag in tags[1:]:
            if tag in "if":
                values.append(struct.unpack_from(">" + tag, raw, at)[0])
                at += 4
            elif tag == "s":
                value, at = text(at)
                values.append(value)
            elif tag == "b":
                size = struct.unpack_from(">i", raw, at)[0]
                values.append(raw[at + 4:at + 4 + size])
                at += 4 + size + (-size % 4)
        return address, values


def osc_value(text):
    for kind in (int, float):
        try:
            return kind(text)
        except ValueError:
            pass
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--bundle",
        type=Path,
        default=DEFAULT_BUNDLE,
        help=f"Linux bundle directory (default: {DEFAULT_BUNDLE})",
    )
    parser.add_argument(
        "--build",
        action="store_true",
        help="build the native host and Linux bundle before capturing",
    )
    parser.add_argument(
        "--sizes",
        type=parse_sizes,
        default=parse_sizes(DEFAULT_SIZES),
        help=f"comma-separated WIDTHxHEIGHT captures (default: {DEFAULT_SIZES})",
    )
    parser.add_argument(
        "--offline",
        action="store_true",
        help="click Work offline and capture the mixer instead of Connections",
    )
    parser.add_argument(
        "--prefs",
        type=Path,
        help="JSON object of saved app preferences to start with",
    )
    parser.add_argument(
        "--role-picker", action="store_true",
        help="with --offline or --mixer, stop at role selection before optional clicks",
    )
    parser.add_argument(
        "--click",
        action="append",
        default=[],
        metavar="X,Y[,WAIT]",
        help="after --offline, click at fractional window coordinates (0..1) "
        "once, in order, to reach a screen (repeatable)",
    )
    parser.add_argument(
        "--steps", type=Path,
        help="file with one --click step per line; # starts a comment",
    )
    parser.add_argument(
        "--mixer", metavar="MODEL",
        help="connect to this simulated X Air model, for example xr12",
    )
    parser.add_argument(
        "--no-connect", action="store_true",
        help="with --mixer, stay on Connections instead of connecting",
    )
    parser.add_argument(
        "--small-targets",
        action="store_true",
        help="start with the large-targets setting off",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=DEFAULT_OUT,
        help=f"capture directory (default: {DEFAULT_OUT})",
    )
    parser.add_argument(
        "--settle",
        type=float,
        default=0.8,
        help="seconds to wait after a resize (default: 0.8)",
    )
    parser.add_argument(
        "--boot-wait",
        type=float,
        default=6.0,
        help="seconds to wait for the Connections screen before --offline click",
    )
    parser.add_argument(
        "--startup",
        type=float,
        default=15.0,
        help="seconds to wait for the first window (default: 15)",
    )
    args = parser.parse_args()

    tools_available()
    bundle = args.bundle.resolve()
    binary = bundle / "openfader"
    if args.build:
        try:
            build(bundle)
        except subprocess.CalledProcessError as error:
            return fail(f"build failed ({error}). Fix the build and rerun.")
    if not binary.exists():
        return fail(
            f"missing {binary}; run with --build or build the Linux app first"
        )

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    state = out / "state"
    shutil.rmtree(state, ignore_errors=True)
    for name in ("home", "data", "config", "cache"):
        (state / name).mkdir(parents=True, exist_ok=True)

    preferences = {}
    if args.small_targets:
        preferences["flutter.openfader.largeTargets"] = False
    if args.mixer and not args.no_connect:
        # The saved mixer reconnects at launch.
        preferences["flutter.openfader.lastMixerAddr"] = "127.0.0.1"
        preferences["flutter.openfader.reconnectLast"] = True
        preferences["flutter.openfader.reconnectArmed"] = True
    if args.prefs:
        preferences.update(json.loads(args.prefs.read_text(encoding="utf-8")))
    if preferences:
        prefs = state / "data" / "com.openfader.openfader"
        prefs.mkdir(parents=True, exist_ok=True)
        (prefs / "shared_preferences.json").write_text(
            json.dumps(preferences),
            encoding="utf-8",
        )

    steps = list(args.click)
    if args.steps:
        steps += [
            line.strip() for line in args.steps.read_text().splitlines()
            if line.strip() and not line.strip().startswith("#")
        ]
    mixer = Mixer(args.mixer, out) if args.mixer else None

    display_number = free_display()
    display = f":{display_number}"
    screen_width = max(1280, max(width for width, _ in args.sizes)) + 100
    screen_height = max(800, max(height for _, height in args.sizes)) + 100
    xvfb = subprocess.Popen(
        [
            "Xvfb",
            display,
            "-screen",
            "0",
            f"{screen_width}x{screen_height}x24",
            "-nolisten",
            "tcp",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    time.sleep(1.0)

    env = os.environ.copy()
    env.update(
        {
            "DISPLAY": display,
            "GDK_BACKEND": "x11",
            "HOME": str(state / "home"),
            "XDG_DATA_HOME": str(state / "data"),
            "XDG_CONFIG_HOME": str(state / "config"),
            "XDG_CACHE_HOME": str(state / "cache"),
            "NO_AT_BRIDGE": "1",
        }
    )
    log_path = out / "app.log"
    log = log_path.open("w", encoding="utf-8")
    app = subprocess.Popen(
        ["dbus-run-session", "--", str(binary)],
        cwd=bundle,
        env=env,
        stdout=log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )

    try:
        window_id, geometry = find_window(display, args.startup)
        if window_id is None:
            log.close()
            lines = log_path.read_text(
                encoding="utf-8", errors="replace"
            ).splitlines()
            tail = "\n".join(lines[-12:])
            return fail(
                "the app window did not appear. Check the GL/EGL stack and "
                f"{log_path}\n{tail}"
            )
        print(
            "visual_qa: window {}x{} on {} (isolated state in {})".format(
                geometry["width"], geometry["height"], display, state
            )
        )

        if not args.offline:
            time.sleep(max(args.boot_wait, args.settle))
        if args.offline:
            # The Connections front door puts Work offline near the lower edge,
            # centred. The staged boot must reach that screen before it is a
            # real target.
            time.sleep(max(args.boot_wait, args.settle))
            # The runner opens at 1280x720 and the app restores its own bounds
            # after the first frame, so read the geometry again before clicking.
            geometry = window_geometry(display, window_id)
            click(
                display,
                window_id,
                geometry["width"] // 2,
                round(geometry["height"] * 0.93),
            )
            time.sleep(args.settle * 2)
        if args.offline or (mixer and not args.no_connect):
            if not args.role_picker:
                geometry = window_geometry(display, window_id)
                click(display, window_id, geometry["width"] // 2,
                      geometry["height"] // 2 - 44)
                time.sleep(args.settle)
            park_mouse(display, screen_width - 5, screen_height - 5)

        if steps:
            resize(display, window_id, args.sizes[0], args.settle)
        for spec in steps:
            # Additive step verbs: shot:NAME captures the current window,
            # size:WxH resizes it, key:NAME sends a key press, text:... types,
            # wait:SECONDS pauses, drag:X,Y,X,Y drags and scroll:X,Y,N scrolls
            # down (up when negative). With --mixer, osc:/address [value...]
            # reads or writes the console directly, and mixer:stop and
            # mixer:start take it off and on the network.
            if spec.startswith("osc:"):
                address, *values = shlex.split(spec[4:])
                if values:
                    mixer.write(address, *map(osc_value, values))
                else:
                    print(f"osc: {address} {mixer.read(address)}", flush=True)
                continue
            if spec.startswith("mixer:"):
                getattr(mixer, {"stop": "stop", "start": "start"}[spec[6:]])()
                continue
            if spec.startswith("wait:"):
                time.sleep(float(spec[5:]))
                continue
            if spec.startswith("text:"):
                subprocess.run(
                    ["xdotool", "type", "--delay", "30", spec[5:]],
                    env={"DISPLAY": display},
                    check=True,
                )
                time.sleep(args.settle)
                continue
            if spec.startswith("drag:"):
                values = [float(part) for part in spec[5:].split(",")]
                geometry = window_geometry(display, window_id)
                drag(display, window_id, [
                    (x * geometry["width"], y * geometry["height"])
                    for x, y in zip(values[::2], values[1::2])
                ])
                time.sleep(args.settle)
                continue
            if spec.startswith("scroll:"):
                x, y, count = spec[7:].split(",")
                geometry = window_geometry(display, window_id)
                subprocess.run(
                    ["xdotool", "mousemove", "--window", str(window_id),
                     str(round(geometry["width"] * float(x))),
                     str(round(geometry["height"] * float(y))),
                     "click", "--repeat", str(abs(int(count))), "--delay", "40",
                     "5" if int(count) > 0 else "4"],
                    env={"DISPLAY": display},
                    check=True,
                )
                time.sleep(args.settle)
                continue
            if spec.startswith("shot:"):
                shot = out / f"{spec[5:]}.png"
                capture(display, window_id, shot)
                print(f"visual_qa: {shot}")
                continue
            if spec.startswith("size:"):
                width, height = parse_sizes(spec[5:])[0]
                resize(display, window_id, (width, height), args.settle)
                continue
            if spec.startswith("key:"):
                subprocess.run(
                    ["xdotool", "key", spec[4:]],
                    env={"DISPLAY": display},
                    check=True,
                )
                time.sleep(args.settle)
                continue
            parts = [float(part) for part in spec.split(",")]
            geometry = window_geometry(display, window_id)
            click(
                display,
                window_id,
                round(geometry["width"] * parts[0]),
                round(geometry["height"] * parts[1]),
            )
            time.sleep(parts[2] if len(parts) > 2 else args.settle * 2)
        if steps:
            park_mouse(display, screen_width - 5, screen_height - 5)

        for width, height in args.sizes:
            resize(display, window_id, (width, height), args.settle)
            park_mouse(display, screen_width - 5, screen_height - 5)
            path = out / f"{width}x{height}.png"
            geometry = capture(display, window_id, path)
            actual = (geometry["width"], geometry["height"])
            if actual != (width, height):
                renamed = out / f"{actual[0]}x{actual[1]}.png"
                path.replace(renamed)
                path = renamed
                print(
                    f"visual_qa: requested {width}x{height}; window is "
                    f"{actual[0]}x{actual[1]} (minimum size or constraints)"
                )
            print(f"visual_qa: {path} ({geometry['width']}x{geometry['height']})")
    finally:
        try:
            os.killpg(app.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(app.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        log.close()
        # The desktop host detaches from the app's process group; stop the one
        # that belongs to this bundle so repeated captures do not pile up.
        if mixer:
            mixer.stop()
        host = f"{bundle}/openfader-serve"
        subprocess.run(["pkill", "-f", host], check=False)
        for _ in range(25):
            if subprocess.run(["pgrep", "-f", host], capture_output=True).returncode:
                break
            time.sleep(0.2)
        else:
            subprocess.run(["pkill", "-9", "-f", host], check=False)
        try:
            os.killpg(xvfb.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            xvfb.wait(timeout=5)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(xvfb.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    print(f"visual_qa: captures in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
