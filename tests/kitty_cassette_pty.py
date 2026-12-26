"""Exercise the *release binary's* Kitty transport on a macOS/Linux PTY.

    python3 tests/kitty_cassette_pty.py target/release/xx-player

This verifies packets and placeholder diffs, not a terminal emulator's GPU output.
The default run includes 60 seconds playing and 30 seconds settled on pause.
Use --quick for a short smoke test. All media and settings are temporary.
"""

import argparse
import array
import base64
import collections
import fcntl
import json
import math
import os
import pathlib
import pty
import re
import select
import signal
import sqlite3
import struct
import tempfile
import termios
import time
import wave
import zlib

BEGIN, END = b"\x1b[?2026h", b"\x1b[?2026l"
PLACEHOLDER = "\U0010eeee".encode()
PACKET = re.compile(rb"\x1b_G([^\x1b]*)\x1b\\")
CELLS = re.compile(rb"\x1b\[([\d;]*)m|" + PLACEHOLDER)
BASE = 0x58580100


def write_png(path, width, height, pixels, channels):
    def chunk(tag, payload):
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload))
    stride = width * channels
    rows = b"".join(b"\0" + pixels[i:i + stride] for i in range(0, len(pixels), stride))
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6 if channels == 4 else 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
    )


def fixture(home, fps):
    cfg, data, music = (home / p for p in ("config", "data", "music"))
    for p in (cfg, data, music):
        p.mkdir(parents=True, exist_ok=True)
    (cfg / "settings.toml").write_text(
        f'language = "en"\n[appearance]\nlayout = "cassette_deck"\n'
        f'images = "kitty"\n[visual]\nfps = {fps}\n'
    )
    tracks = []
    for name, freq, rgb in (("A", 330, (44, 170, 204)), ("B", 440, (204, 102, 44))):
        album = music / name
        album.mkdir()
        path = album / f"{name}.wav"
        samples = array.array("h", (int(2000 * math.sin(math.tau * freq * i / 8000)) for i in range(8000)))
        with wave.open(str(path), "wb") as w:
            w.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
            w.writeframes(samples.tobytes() * 180)
        # Distinct, valid PNG folder covers (no external image/audio dependency).
        write_png(album / "cover.png", 32, 32, bytes(rgb) * (32 * 32), 3)
        tracks.append(str(path))
    with sqlite3.connect(data / "library.sqlite3") as db:
        db.execute("CREATE TABLE roots(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE)")
        db.execute("INSERT INTO roots(path) VALUES(?)", (str(music),))
    (data / "session.toml").write_text(f'queue = {json.dumps(tracks)}\ncurrent=0\nrepeat="all"\n')


class Transport:
    def __init__(self):
        self.buffer = b""
        self.images = {}
        self.visible = {}
        self.frames = self.uploads = self.clears = 0
        self.strict = True
        self.changed_slots = collections.Counter()
        self.payloads = collections.defaultdict(set)
        self.black_slots = set()
        self.capture_dir = None
        self.capture_slot = None
        self.captures = 0

    def push(self, data):
        self.buffer += data
        while True:
            start = self.buffer.find(BEGIN)
            if start < 0:
                self.clears += self.buffer[:-len(BEGIN)].count(b"\x1b[2J")
                self.buffer = self.buffer[-len(BEGIN):]
                return
            self.clears += self.buffer[:start].count(b"\x1b[2J")
            self.buffer = self.buffer[start:]
            end = self.buffer.find(END, len(BEGIN))
            if end < 0:
                return
            self.frame(self.buffer[len(BEGIN):end])
            self.buffer = self.buffer[end + len(END):]

    def frame(self, frame):
        self.frames += 1
        self.clears += frame.count(b"\x1b[2J")
        new = {}
        pending = None
        fg = None
        refs = collections.Counter()

        def cells(text):
            nonlocal fg
            for match in CELLS.finditer(text):
                if match[1] is not None:
                    params = iter(int(p or b"0") for p in match[1].split(b";"))
                    for p in params:
                        if p in (38, 48, 58):
                            kind = next(params, 0)
                            if kind == 2:
                                r, g, b = (next(params, 0) for _ in range(3))
                                if p == 38:
                                    fg = (BASE & 0xFF000000) | (r << 16) | (g << 8) | b
                            elif kind == 5:
                                next(params, 0)
                                if p == 38:
                                    fg = None
                        elif p in (0, 39) or 30 <= p <= 37 or 90 <= p <= 97:
                            fg = None
                elif fg is not None and BASE <= fg < BASE + 64:
                    assert fg in self.images, f"placeholder references incomplete or deleted image {fg}"
                    refs[fg] += 1

        pos = 0
        for packet in PACKET.finditer(frame):
            cells(frame[pos:packet.start()])
            pos = packet.end()
            header, _, payload = packet[1].partition(b";")
            keys = dict(k.split(b"=", 1) for k in header.split(b",") if b"=" in k)
            image_id = int(keys.get(b"i", 0))
            if keys.get(b"a") == b"d" and BASE <= image_id < BASE + 64:
                if self.strict:
                    assert self.visible.get(image_id & ~1) != image_id, "deleted the currently visible bank"
                self.images.pop(image_id, None)
            if keys.get(b"a") == b"T" and BASE <= image_id < BASE + 64:
                assert pending is None
                if self.strict:
                    assert self.visible.get(image_id & ~1) != image_id, "retransmitted a visible bank"
                pending = (image_id, keys, bytearray())
            if pending is not None:
                pending[2].extend(payload)
                if keys.get(b"m", b"0") == b"0":
                    image_id, meta, encoded = pending
                    raw = base64.b64decode(encoded, validate=True)
                    if meta.get(b"o") == b"z":
                        raw = zlib.decompress(raw)
                    assert len(raw) == int(meta[b"s"]) * int(meta[b"v"]) * 4
                    assert raw[3::4] == b"\xff" * (len(raw) // 4), "non-opaque cassette pixels"
                    if not (any(raw[0::4]) or any(raw[1::4]) or any(raw[2::4])):
                        self.black_slots.add(image_id & ~1)
                    cols, rows = int(meta[b"c"]), int(meta[b"r"])
                    self.images[image_id] = (cols, rows)
                    self.payloads[image_id & ~1].add(zlib.crc32(raw))
                    if self.capture_dir is not None and image_id & ~1 == self.capture_slot and self.captures < 8:
                        self.captures += 1
                        write_png(self.capture_dir / f"mechanism-{self.captures:02}.png", int(meta[b"s"]), int(meta[b"v"]), raw, 4)
                    new[image_id] = cols * rows
                    self.uploads += 1
                    self.changed_slots[image_id & ~1] += 1
                    pending = None
        cells(frame[pos:])
        assert pending is None, "unfinished image transmission at end of frame"
        for image_id, count in new.items():
            if self.strict:
                assert refs[image_id] == count, ("missing placeholder cells", image_id, refs[image_id], count)
            if refs[image_id]:
                self.visible[image_id & ~1] = image_id
        assert len(self.images) <= 64


class Run:
    def __init__(self, binary, home):
        self.transport = Transport()
        self.replied = False
        self.query = b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            env = dict(os.environ, XX_PLAYER_HOME=str(home), XX_PLAYER_OUTPUT="null", TERM="xterm-256color", COLORTERM="truecolor")
            for key in ("NO_COLOR", "XX_PLAYER_NO_GRAPHICS_QUERY", "TMUX", "WEZTERM_EXECUTABLE", "KONSOLE_VERSION"):
                env.pop(key, None)
            os.execve(binary, [binary], env)
        self.resize(40, 120)

    def resize(self, rows, cols):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * 10, rows * 20))
        os.kill(self.pid, signal.SIGWINCH)

    def pump(self, seconds):
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            if not select.select([self.fd], [], [], min(0.05, max(0, until - time.monotonic())))[0]:
                continue
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                return False
            if not data:
                return False
            if not self.replied:
                self.query += data
                if b"\x1b[5n" in self.query:
                    os.write(self.fd, b"\x1b_Gi=31;OK\x1b\\\x1b_Gi=32;OK\x1b\\\x1b[?1;2c\x1b[6;20;10t\x1b[0n")
                    self.replied = True
            self.transport.push(data)
        return True

    def send(self, keys, seconds=0.25):
        os.write(self.fd, keys)
        assert self.pump(seconds), "player exited unexpectedly"

    def close(self):
        self.transport.strict = False
        try:
            os.write(self.fd, b"q")
            self.pump(2)
        except OSError:
            pass
        finally:
            os.close(self.fd)
            child, status = os.waitpid(self.pid, os.WNOHANG)
            if not child:
                os.kill(self.pid, signal.SIGTERM)
                _, status = os.waitpid(self.pid, 0)
        return os.waitstatus_to_exitcode(status)


def exercise(binary, home, fps, play, pause, capture_dir=None):
    fixture(home, fps)
    run = Run(binary, home)
    t = run.transport
    try:
        assert run.pump(3) and t.uploads > 0, "native Kitty cassette did not appear"
        run.send(b" ")
        before = t.uploads
        clears = t.clears
        assert run.pump(play)
        assert t.uploads - before >= max(2, play * 2), "no reel animation during playback"
        assert t.clears == clears, "clear during steady playback"
        moving = t.changed_slots.most_common(1)[0][0]
        assert len(t.payloads[moving]) > 2, "identical animation frames"
        assert moving not in t.black_slots, "solid black image uploaded for the mechanism"
        played = t.uploads - before
        run.send(b" ", 2)
        before, clears = t.uploads, t.clears
        assert run.pump(pause)
        for key in (b"\x1b[A", b"\x1b[B") * 3:
            run.send(key)
        assert t.uploads == before, "settled paused deck retransmitted graphics"
        assert t.clears == clears, "clear during pause/navigation"
        # A palette change rebuilds the surface but must never clear it first.
        run.send(b"c", 0.6)
        assert t.clears == clears and t.uploads > before, "palette change cleared or failed to upload"
        if capture_dir is not None:
            capture_dir.mkdir(parents=True, exist_ok=True)
            t.capture_dir, t.capture_slot = capture_dir, moving
        for _ in range(2):
            run.send(b" ", 0.6)
            run.send(b" ", 0.6)
        run.send(b"\x1b[1;2C")  # shift-right seek
        run.send(b"\x1b[1;2D")  # shift-left seek
        before = t.uploads
        run.send(b"n", 1.5)  # next track and its distinct folder artwork
        run.send(b"p", 1.5)
        assert t.uploads > before, "track switch did not refresh the cassette"
        t.strict = False  # layout switch/resize intentionally changes the visible region
        for _ in range(8):
            run.send(b"o", 0.25)
        t.strict = True
        before = t.uploads
        run.resize(30, 100)
        assert run.pump(0.8)
        run.resize(40, 120)
        assert run.pump(0.8)
        assert t.uploads > before, "resizing did not restore the native cassette"
        print(f"{fps} FPS: {played} playing uploads in {play}s, 0 paused uploads in {pause}s + navigation, "
              f"{t.frames} synchronized frames, {len(t.images)} cached images", flush=True)
    finally:
        status = run.close()
    assert status == 0, f"player did not exit cleanly ({status})"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda p: str(pathlib.Path(p).resolve()))
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--capture-dir", type=pathlib.Path, help="write eight consecutive uploaded mechanism images (not terminal screenshots)")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="xx-kitty-test-") as folder:
        root = pathlib.Path(folder)
        exercise(args.binary, root / "60fps", 60, 3 if args.quick else 60, 2 if args.quick else 30, args.capture_dir)
        exercise(args.binary, root / "15fps", 15, 3, 2)
