"""Records player.gif and next.gif from the real app, because a test has no window that mpv can play in.

    cargo build --release
    python docs/previews/player.py          # the player
    python docs/previews/player.py next     # going on with the next episode

They are saved to target/preview. Needs Windows, Python, mpv and ffmpeg. The app opens for about 30 seconds with a data folder of
its own. Do not cover it with the mouse. The video is drawn here, so it belongs to nobody else.
"""
import ctypes as C, ctypes.wintypes as W, hashlib, json, os, subprocess, sys, tempfile, time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
OUT = os.path.join(ROOT, "target", "preview")
FPS = 10
SHOW = "Moonlit Road"
user, gdi, nt, kernel = C.windll.user32, C.windll.gdi32, C.windll.ntdll, C.windll.kernel32


def ffmpeg(*args, **kw):
    subprocess.run(["ffmpeg", "-y", "-v", "error", *args], check=True, **kw)


def scene(folder, files):
    """Hills under the moon, with two sounds and two subtitles."""
    def still(name, size, geq, after=""):
        ffmpeg("-f", "lavfi", "-i", f"color=black:s={size},format=rgba", "-vf", f"geq={geq}{after}", "-frames:v", "1", f"{folder}/{name}.png")
    chance = "mod(abs(sin(X*12.9898+Y*78.233)*43758.5453),1)"
    still("sky", "1280x720", "r='20+Y*0.097':g='20+Y*0.06':b='60+Y*0.086':a=255")
    still("stars", "1280x720", f"r=255:g=250:b=235:a='if(gt({chance},0.9992),190,0)'")
    still("moon", "400x400", "r=255:g=241:b=214:a='if(lt(hypot(X-200,Y-200),70),255,clip(110-(hypot(X-200,Y-200)-70)*0.9,0,110))'")
    still("petals", "320x180", f"r=255:g=183:b=209:a='if(gt({chance},0.9991),255,0)'", ",scale=1280:720:flags=gauss")
    for name, (r, g, b), y, h, p, q, s in [("far", (43, 47, 94), 450, 55, 3, 7, 1), ("mid", (29, 32, 72), 540, 45, 5, 11, 2), ("near", (14, 16, 40), 640, 28, 7, 17, 3)]:
        edge = f"{y}-{h}*(sin(2*PI*X*{p}/1280+{s})+0.45*sin(2*PI*X*{q}/1280+{s * 2})+0.18*sin(2*PI*X*19/1280))"
        still(name, "2560x720", f"r={r}:g={g}:b={b}:a='if(gt(Y,{edge}),255,0)'")
    lines = {"en": ("The moon is so bright tonight.", "Let's follow the road a little longer."), "es": ("¡Qué brillante está la luna!", "Sigamos el camino un poco más.")}
    for code, two in lines.items():
        # Short ones, because mpv does not look back for a line that started before the place you jump to.
        spoken = "".join(f"Dialogue: 0,0:{t // 60:02}:{t % 60:02}.00,0:{(t + 4) // 60:02}:{(t + 4) % 60:02}.00,D,,0,0,0,,{two[t // 32 % 2]}\n" for t in range(0, 80, 4))
        with open(f"{folder}/{code}.ass", "w", encoding="utf8") as f:
            f.write("[Script Info]\nPlayResX: 1280\nPlayResY: 720\n[V4+ Styles]\n"
                    "Format: Name, Fontname, Fontsize, PrimaryColour, OutlineColour, Outline, Shadow, Alignment, MarginL, MarginR, MarginV\n"
                    "Style: D,Segoe UI Semibold,46,&H00FFFFFF,&H00301830,3,0,2,40,40,40\n[Events]\n"
                    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                    + spoken)
    names = ["sky", "stars", "moon", "far", "mid", "near", "petals"]
    inputs = [a for n in names for a in ("-loop", "1", "-r", "24", "-i", f"{folder}/{n}.png")]
    wind, fall = "mod(t*60,1280)", "mod(t*70,720)"
    graph = ("[6]split=4[p1][p2][p3][p4];[0][1]overlay[a];[a][2]overlay=x=760:y=20[b];"
             "[b][3]overlay=x='-mod(t*14,1280)'[c];[c][4]overlay=x='-mod(t*34,1280)'[d];[d][5]overlay=x='-mod(t*80,1280)'[e];"
             f"[e][p1]overlay=x='-{wind}':y='{fall}'[f];[f][p2]overlay=x='-{wind}':y='{fall}-720'[g];"
             f"[g][p3]overlay=x='1280-{wind}':y='{fall}'[h];[h][p4]overlay=x='1280-{wind}':y='{fall}-720',format=yuv420p[v]")
    ffmpeg(*inputs, "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-i", f"{folder}/en.ass", "-i", f"{folder}/es.ass",
           "-filter_complex", graph, "-map", "[v]", "-map", "7", "-map", "7", "-map", "8", "-map", "9", "-t", "80",
           "-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-c:a", "aac", "-c:s", "ass",
           "-metadata:s:a:0", "language=jpn", "-metadata:s:a:1", "language=eng", "-metadata:s:a:1", "title=English Dub",
           "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=Full Subtitles", "-metadata:s:s:1", "language=spa",
           "-disposition:s:0", "default", files[0])
    for other in files[1:]:
        with open(files[0], "rb") as a, open(other, "wb") as b:
            b.write(a.read())


class Header(C.Structure):
    _fields_ = [("size", W.DWORD), ("w", C.c_long), ("h", C.c_long), ("planes", W.WORD), ("bits", W.WORD), ("rest", W.DWORD * 6)]


def declare():
    C.windll.shcore.SetProcessDpiAwareness(2)
    H, I = W.HANDLE, C.c_int
    for lib, name, result, args in [
        (user, "GetDC", H, [H]), (user, "PrintWindow", I, [H, H, W.UINT]), (user, "PostMessageW", I, [H, W.UINT, W.WPARAM, W.LPARAM]),
        (user, "GetWindowRect", I, [H, C.POINTER(W.RECT)]), (gdi, "CreateCompatibleDC", H, [H]), (gdi, "SelectObject", H, [H, H]),
        (gdi, "CreateDIBSection", H, [H, C.c_void_p, W.UINT, C.POINTER(C.c_void_p), H, W.DWORD]),
        (kernel, "OpenProcess", H, [W.DWORD, I, W.DWORD]), (nt, "NtSuspendProcess", I, [H]), (nt, "NtResumeProcess", I, [H]),
    ]:
        f = getattr(lib, name)
        f.restype, f.argtypes = result, args


ARROW = ["X", "XX", "X.X", "X..X", "X...X", "X....X", "X.....X", "X......X", "X.......X", "X........X", "X.........X", "X......XXXXX",
         "X...X..X", "X..XX..X", "X.X  X..X", "XX   X..X", "X     X..X", "      X..X", "       XX"]


class Film:
    def __init__(self, app, window, name):
        self.window, self.mouse, self.odd = window, (640, 330), 0
        self.app = kernel.OpenProcess(0x800, 0, app)
        r = W.RECT()
        user.GetWindowRect(window, C.byref(r))
        self.x, self.y, self.w, self.h = r.left, r.top, r.right - r.left, r.bottom - r.top
        self.dc = gdi.CreateCompatibleDC(user.GetDC(None))
        self.bits = C.c_void_p()
        head = Header(40, self.w, -self.h, 1, 32)
        gdi.SelectObject(self.dc, gdi.CreateDIBSection(self.dc, C.byref(head), 0, C.byref(self.bits), None, 0))
        self.gif, self.raw = f"{OUT}/{name}.gif", f"{OUT}/{name}.mkv"
        self.pipe = subprocess.Popen(["ffmpeg", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "bgr0", "-s", f"{self.w}x{self.h}", "-r", str(FPS), "-i", "-",
                                      "-c:v", "libx264rgb", "-preset", "ultrafast", "-crf", "0", self.raw], stdin=subprocess.PIPE)
        self.due = time.perf_counter()

    def send(self, *messages):
        """All at once: Windows sees that the real mouse is elsewhere, and would say so in between."""
        nt.NtSuspendProcess(self.app)
        for message, w, l in messages:
            user.PostMessageW(self.window, message, w, l)
        nt.NtResumeProcess(self.app)

    def at(self):
        self.odd ^= 1  # the same place twice is not a move
        return self.mouse[1] << 16 | self.mouse[0] + self.odd

    def frame(self):
        time.sleep(max(0, self.due - time.perf_counter()))
        self.due += 1 / FPS
        user.PrintWindow(self.window, self.dc, 2)
        gdi.GdiFlush()
        picture = bytearray(C.string_at(self.bits, self.w * self.h * 4))
        if self.mouse:
            for y, row in enumerate(ARROW):
                for x, dot in enumerate(row):
                    px, py = self.mouse[0] + x, self.mouse[1] + y
                    if dot != " " and px < self.w and py < self.h:
                        i = (py * self.w + px) * 4
                        picture[i:i + 3] = b"\0\0\0" if dot == "X" else b"\xff\xff\xff"
        self.pipe.stdin.write(picture)

    def film(self, seconds):
        for _ in range(round(seconds * FPS)):
            self.frame()

    def go(self, x, y, seconds=0.7):
        """`x` and `y` for a window of 1280 by 720."""
        (a, b), n = self.mouse, round(seconds * FPS)
        for i in range(1, n + 1):
            t = i / n
            t = t * t * (3 - 2 * t)
            self.mouse = round(a + (x - a) * t), round(b + (y - b) * t)
            self.send((0x200, 0, self.at()))
            self.frame()

    def click(self, x=None, y=None):
        if x is not None:
            self.go(x, y)
        l = self.at()
        self.send((0x200, 0, l), (0x201, 1, l), (0x202, 0, l))
        self.film(0.25)

    def wheel(self, notches):
        for _ in range(abs(notches)):
            self.send((0x20A, ((120 if notches > 0 else -120) & 0xFFFF) << 16, (self.y + 300) << 16 | self.x + 600))
            self.film(0.17)

    def hide(self, seconds):
        """The app hides the pointer together with the controls."""
        self.film(2.1)
        mouse, self.mouse = self.mouse, None
        self.film(seconds)
        self.mouse = mouse

    def end(self):
        self.pipe.stdin.close()
        self.pipe.wait()
        looks = "scale=1000:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128:stats_mode=full[p];[b][p]paletteuse=dither=none:diff_mode=rectangle"
        ffmpeg("-i", self.raw, "-filter_complex", looks, self.gif)


def windows(pid):
    found = []

    @C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
    def see(h, _):
        owner, title = W.DWORD(), C.create_unicode_buffer(50)
        user.GetWindowThreadProcessId(W.HWND(h), C.byref(owner))
        user.GetWindowTextW(W.HWND(h), title, 50)
        if owner.value == pid and title.value == "AniCookie" and user.IsWindowVisible(W.HWND(h)):
            found.append(h)
        return True
    user.EnumWindows(see, 0)
    return found


def torrent(video, to):
    with open(video, "rb") as f:
        data = f.read()
    part, name = 1 << 18, os.path.basename(video).encode()
    sums = b"".join(hashlib.sha1(data[i:i + part]).digest() for i in range(0, len(data), part))
    with open(to, "wb") as f:
        f.write(b"d4:infod6:lengthi%de4:name%d:%s12:piece lengthi%de6:pieces%d:%see" % (len(data), len(name), name, part, len(sums), sums))


def downloads(tmp):
    """Three downloaded episodes, the first one started."""
    data, folder = os.path.join(tmp, "data"), os.path.join(tmp, SHOW)
    os.makedirs(data)
    os.makedirs(folder)
    files = [os.path.join(folder, f"[Group] {SHOW} - {n:02} [1080p].mkv") for n in (1, 2, 3)]
    scene(tmp, files)
    json.dump(dict(download_dir=tmp, port=26904, port_forwarding=False, anilist=False, updates=False, resolution=[1280, 720]), open(f"{data}/settings.json", "w"))
    json.dump([dict(path=f, group=SHOW, size=os.path.getsize(f), position=0 if i else 14.0, duration=0 if i else 80.0) for i, f in enumerate(files)], open(f"{data}/library.json", "w"))


def streams(tmp):
    """Two streamed episodes, the first one almost over."""
    files = [os.path.join(tmp, f"[Group] {SHOW} - {n:02} [1080p].mkv") for n in (1, 2)]
    scene(tmp, files)
    with open(files[1], "ab") as f:
        f.write(b"\xec\x81\0")  # an empty element, or both would be the same torrent
    for n, video in enumerate(files, 1):
        torrent(video, os.path.join(tmp, f"{n}.torrent"))
    subprocess.run(["cargo", "test", "--locked", "-q", "prepare_streams", "--", "--ignored"], cwd=ROOT, env=dict(os.environ, PREVIEW_DIR=tmp), stdout=subprocess.DEVNULL, check=True)


def main():
    name = "next" if sys.argv[1:] == ["next"] else "player"
    prepare, film = (streams, act_next) if name == "next" else (downloads, act)
    declare()
    os.makedirs(OUT, exist_ok=True)
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        prepare(tmp)
        app = subprocess.Popen([os.path.join(ROOT, "target", "release", "anicookie.exe")], env=dict(os.environ, ANICOOKIE_DIR=os.path.join(tmp, "data")), stderr=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        try:
            while not windows(app.pid):
                time.sleep(0.1)
            time.sleep(2.5)
            f = Film(app.pid, windows(app.pid)[0], name)
            film(f)
            f.end()
        finally:
            app.kill()


def start(f):
    for x, y in [(320, 33), (110, 300), (122, 424)]:  # Watch, the show, Resume
        f.mouse = x, y
        l = f.at()
        f.send((0x200, 0, l), (0x201, 1, l), (0x202, 0, l))
        time.sleep(1)


def act_next(f):
    start(f)
    f.mouse, f.due = (640, 330), time.perf_counter()
    f.film(3.2)
    f.click(1177, 587)  # Play episode 2
    f.film(1.6)
    f.go(560, 380)  # for its name to show
    f.film(1.6)
    f.film(0.5)


def act(f):
    start(f)
    time.sleep(1)
    f.mouse, f.due = (640, 330), time.perf_counter()
    f.film(0.6)
    f.click(910, 689)  # Subtitles
    f.film(0.7)
    f.click(890, 648)  # Spanish
    f.film(0.8)
    f.go(560, 340)
    f.wheel(-6)
    f.wheel(3)
    f.click(790, 649)  # further on
    f.film(0.9)
    f.click(1048, 689)  # Audio
    f.film(0.6)
    f.click(1030, 648)  # English Dub
    f.film(0.6)
    f.click(332, 689)  # Next
    f.go(640, 360)
    f.hide(1.8)


if __name__ == "__main__":
    main()
