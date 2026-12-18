"""Release binary acceptance tests in a pseudoterminal (Linux/macOS, without graphics protocols).

Run:
    cargo build --release
    ./target/release/xx-player --gen-test-media /tmp/xx/media
    python3 tests/pty_acceptance.py /tmp/xx ./target/release/xx-player /tmp/xx/media

Requires ffmpeg (a 60-second FLAC with PICTURE); run A plays on the default physical audio device.

Run A: first launch → create a folder with Cyrillic characters → add FLAC with cover art and a damaged file →
F5 → search → playback (physical device) → EQ → color/layout → mini mode → pause → exit.
Run B: restart → restore the paused queue → demo → resize to 1×1 and back → exit.
Run C: no device (XX_PLAYER_OUTPUT=none) → error → press Space again → exit, restoring the terminal.
"""
import os, pty, sys, time, select, shutil, signal, fcntl, termios, struct, re
CSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b[()][0-9A-B]")

S = sys.argv[1]; BIN = sys.argv[2]; MEDIA = sys.argv[3]
HOME = S + "/xxh5"
shutil.rmtree(HOME, ignore_errors=True)
os.makedirs(os.path.join(HOME, "config"), exist_ok=True)
with open(os.path.join(HOME, "config", "settings.toml"), "w", encoding="utf-8") as cfg:
    cfg.write('language = "ru"\n')
ROOT = S + "/Моя музыка"
shutil.rmtree(ROOT, ignore_errors=True)


class Run:
    def __init__(self, name, extra_env=None, rows=36, cols=120, args=()):
        self.name = name
        env = dict(os.environ, XX_PLAYER_HOME=HOME, TERM="xterm-256color", COLORTERM="truecolor")
        env.pop("XX_PLAYER_OUTPUT", None)
        env.pop("XX_PLAYER_NO_GRAPHICS_QUERY", None)
        env.update(extra_env or {})
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execve(BIN, [BIN, *args], env)
        self.resize(rows, cols)
        self.out = b""
        self.status = None

    def resize(self, rows, cols):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        try:
            os.kill(self.pid, signal.SIGWINCH)
        except ProcessLookupError:
            pass

    def alive(self):
        if self.status is not None:
            return False
        p, st = os.waitpid(self.pid, os.WNOHANG)
        if p:
            self.status = st
        return p == 0

    def pump(self, t):
        end = time.time() + t
        while time.time() < end:
            r, _, _ = select.select([self.fd], [], [], 0.05)
            if r:
                try:
                    d = os.read(self.fd, 65536)
                except OSError:
                    return
                self.out += d

    def send(self, b, t=0.5):
        if not self.alive():
            raise SystemExit(f"[{self.name}] процесс завершился раньше времени: {self.text()[-2000:]}")
        os.write(self.fd, b)
        self.pump(t)

    def mark(self):
        return len(self.out)

    def since(self, m):
        return CSI.sub("", self.out[m:].decode("utf-8", "replace"))

    def text(self):
        return CSI.sub("", self.out.decode("utf-8", "replace"))

    def quit(self):
        self.send(b"q", 1.5)
        t0 = time.time()
        while self.alive() and time.time() - t0 < 5:
            self.pump(0.1)
        if self.status is None:
            os.kill(self.pid, signal.SIGKILL)
            raise SystemExit(f"[{self.name}] не завершился по q")
        code = os.waitstatus_to_exitcode(self.status)
        tail = self.out[-400:]
        return code, b"\x1b[?1049l" in tail, b"\x1b[?25h" in tail


LONG = os.path.join(S, "long.flac")
if not os.path.exists(LONG):
    import subprocess
    subprocess.run([
        "ffmpeg", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", "sine=frequency=330:sample_rate=44100:duration=60",
        "-i", os.path.join(MEDIA, "Синтетика/Низы/cover.png"),
        "-map", "0:a", "-map", "1:v", "-ac", "2", "-af", "volume=0.15",
        "-c:a", "flac", "-c:v", "png", "-disposition:v", "attached_pic",
        "-metadata", "title=Привет, мир", "-metadata", "artist=Синтетический исполнитель",
        "-metadata", "album=Проверочный альбом", "-metadata", "track=1", LONG,
    ], check=True)

results = []
def check(name, cond, detail=""):
    results.append((name, bool(cond)))
    print(("[OK]   " if cond else "[FAIL] ") + name + (f" — {detail}" if detail else ""))


# ---------------------------------------------------------------- A
a = Run("A")
t0 = time.time(); a.pump(3.0)
check("A: старт без ответа на запрос графики", a.alive() and "Добро пожаловать" in a.text(),
      f"{round(time.time()-t0,1)} с")
a.send(b"3", 0.4)                       # "Create a folder"
a.send(b"\x15", 0.2)                    # Ctrl+U clears the field.
a.send(ROOT.encode() + b"\r", 2.0)
check("A: папка с кириллицей создана", os.path.isdir(ROOT))
alb = os.path.join(ROOT, "Проверочный альбом")
os.makedirs(alb, exist_ok=True)
shutil.copy(LONG, os.path.join(alb, "01 Привет, мир.flac"))  # 60 seconds, PICTURE
with open(os.path.join(alb, "битый.flac"), "wb") as f:
    f.write(b"fLaC\0\0garbage")
before = open(os.path.join(alb, "01 Привет, мир.flac"), "rb").read()
m = a.mark()
a.send(b"\x1b[15~", 3.0)                # F5
check("A: F5 → скан нашёл трек", "Все треки" in a.since(m) or "+1" in a.since(m), "")
m = a.mark()
a.send(b"/", 0.3); a.send("привет".encode(), 0.8)
check("A: поиск находит трек", "Привет, мир" in a.since(m))
a.send(b"\r", 0.6)                      # open the result
a.send(b"\r", 0.6); a.send(b"\r", 1.5)  # navigate to the track and play it
m = a.mark()
a.pump(1.5)
txt = a.since(m)
flat = re.sub(r"\s+", "", a.text())
check("A: воспроизведение на реальном устройстве 44.1 кГц", "[||]" in flat and "ПРИВЕТ,МИР" in flat.upper() and "Вывод:44100Hz·F32·2кан·Динамики" in flat)
m = a.mark(); a.send(b"e", 0.8)
check("A: EQ открыт", "Эквалайзер" in a.since(m))
a.send(b"\x1b", 0.5)
for k in [b"c", b"o", b"c", b"o", b"c", b"o"]:
    a.send(k, 0.5)
m = a.mark(); a.send(b"v", 0.8)
check("A: мини-режим", a.alive())
a.send(b"v", 0.5)
m = a.mark()
a.send(b" ", 0.8)                       # pause
check("A: пауза", "▶" in a.since(m))
check("A: обложка из тегов", "Обложка: из тегов" in a.text())
code, alt, cur = a.quit()
check("A: выход 0, терминал восстановлен", code == 0 and alt and cur, f"code={code} alt={alt} cursor={cur}")
check("A: аудиофайл не изменён", open(os.path.join(alb, "01 Привет, мир.flac"), "rb").read() == before)
open(S + "/pty5_A.out", "w").write(a.text())

# ---------------------------------------------------------------- B
b = Run("B", rows=30, cols=100)
b.pump(3.5)
check("B: очередь восстановлена", "Привет, мир" in b.text())
b_flat = re.sub(r"\s+", "", b.text())
check("B: восстановлено на паузе", "PAUSE" in b_flat and "[||]" not in b_flat)
for (r, c) in [(20, 60), (8, 30), (3, 18), (1, 1), (2, 10), (40, 160), (30, 100)]:
    b.resize(r, c); b.pump(0.5)
check("B: resize до 1×1 и обратно без падения", b.alive())
b.send(b"v", 0.4); b.resize(8, 30); b.pump(0.5); b.resize(1, 1); b.pump(0.5); b.resize(30, 100); b.send(b"v", 0.5)
check("B: мини-режим при resize", b.alive())
code, alt, cur = b.quit()
check("B: выход 0, терминал восстановлен", code == 0 and alt and cur, f"code={code}")
open(S + "/pty5_B.out", "w").write(b.text())

# ---------------------------------------------------------------- D: demo over the restored queue
d = Run("D", args=("--demo",))
d.pump(3.0)
check("D: демо", "ДЕМО" in d.text())
m = d.mark(); d.send(b"\x1b", 0.8)
check("D: Esc из демо → медиатека, очередь на месте", "Медиатека" in d.since(m) and "Привет, мир" in d.text())
code, alt, cur = d.quit()
check("D: выход", code == 0 and alt and cur, f"code={code}")

# ---------------------------------------------------------------- C
c = Run("C", extra_env={"XX_PLAYER_OUTPUT": "none"})
c.pump(3.5)
c.send(b" ", 1.0)
check("C: нет устройства — сообщение", "нет устройства" in c.text(), "")
c.send(b"n", 0.6); c.send(b"e", 0.4); c.send(b"\x1b", 0.3)
code, alt, cur = c.quit()
check("C: выход после ошибки: 0, терминал восстановлен", code == 0 and alt and cur, f"code={code}")
open(S + "/pty5_C.out", "w").write(c.text())

fails = [n for n, ok in results if not ok]
print(f"\nИтого: {len(results) - len(fails)}/{len(results)} OK")
sys.exit(1 if fails else 0)
