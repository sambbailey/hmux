"""Tests hmux-sim on a simulator of its own, hmux-sim-test, which it creates and deletes.
Run ./test.sh first. An argument is a folder that gets screenshots for looking at."""
import http.server, json, os, select, struct, subprocess, sys, tempfile, threading, time
HERE = os.path.dirname(os.path.abspath(__file__))
SIM = HERE + '/.build/hmux-sim'
DEV = subprocess.run(['xcode-select', '-p'], capture_output=True, text=True, check=True).stdout.strip()
passed = failed = 0

def report(name, ok, note=''):
    global passed, failed
    passed += bool(ok); failed += not ok
    print('ok  ' if ok else 'FAIL', name, note, flush=True)

def simctl(*a, check=True):
    return subprocess.run([DEV + '/usr/bin/simctl', *a], capture_output=True, text=True, check=check).stdout.strip()

class Stream:
    def __init__(self, udid, height=1400):
        self.p = subprocess.Popen([SIM, 'stream', udid, '--max-height', str(height)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.buf = b''
    def next(self, within):
        """(kind, payload), or None at the end or when `within` seconds are over.
        Signs of life (kind 5) are passed over."""
        end = time.time() + within
        while True:
            if len(self.buf) >= 4:
                n = struct.unpack('>I', self.buf[:4])[0]
                if len(self.buf) >= 4 + n:
                    m, self.buf = self.buf[4:4 + n], self.buf[4 + n:]
                    if m[0] == 5: continue
                    return m[0], m[1:]
            r, _, _ = select.select([self.p.stdout], [], [], max(0, end - time.time()))
            if not r: return None
            b = os.read(self.p.stdout.fileno(), 1 << 20)
            if not b: return None
            self.buf += b
    def say(self, **o):
        self.p.stdin.write((json.dumps(o) + '\n').encode()); self.p.stdin.flush()
    def quiet(self, still=.7, limit=8):
        end = time.time() + limit
        while time.time() < end and self.next(still): pass
    def find(self, kind, within):
        end = time.time() + within
        while time.time() < end:
            m = self.next(end - time.time())
            if m is None or m[0] == kind: return m
    def tap(self, x, y):
        self.say(t='touch', phase='down', x=x, y=y); time.sleep(.05); self.say(t='touch', phase='up', x=x, y=y)
    def look(self, n, within=4):
        self.say(t='look', n=n)
        return self.still(within)
    def still(self, within=4):
        """The answer to a look: (about, jpeg), or ({}, b'') without one."""
        m = self.find(6, within)
        if not m or m[0] != 6: return {}, b''
        end = 4 + struct.unpack('>I', m[1][:4])[0]
        return json.loads(m[1][4:end]), m[1][end:]

def size_of(jpeg):
    """(width, height) as the JPEG itself has them."""
    i = 2
    while i + 9 <= len(jpeg):
        if jpeg[i + 1] in (0xC0, 0xC1, 0xC2): return struct.unpack('>HH', jpeg[i + 5:i + 9])[::-1]
        i += 2 + struct.unpack('>H', jpeg[i + 2:i + 4])[0]
def small(jpeg):
    """The pixels of the picture at 32 px."""
    with tempfile.TemporaryDirectory() as d:
        open(d + '/a.jpg', 'wb').write(jpeg)
        subprocess.run(['sips', '-Z', '32', '-s', 'format', 'bmp', d + '/a.jpg', '--out', d + '/a.bmp'], capture_output=True, check=True)
        b = open(d + '/a.bmp', 'rb').read()
    return b[struct.unpack('<I', b[10:14])[0]:]
def differ(a, b):
    """Mean difference of two pictures, 0 to 255."""
    if not a or not b: return 255
    a, b = small(a), small(b)
    return sum(abs(x - y) for x, y in zip(a, b)) / len(a) if len(a) == len(b) else 255
# A page that never stands still.
MOVING = '<meta name=viewport content="width=device-width"><style>div{height:100vh;animation:a 1s linear infinite alternate}@keyframes a{from{background:#000}to{background:#fff}}</style><div></div>'
class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200); self.send_header('Content-Type', 'text/html'); self.end_headers(); self.wfile.write(MOVING.encode())
    def log_message(self, *a): pass
def info_of(m): return json.loads(m[1]) if m and m[0] in (1, 4) else {}
def shot(name):
    if len(sys.argv) > 1: simctl('io', udid, 'screenshot', f'{sys.argv[1]}/{name}.png')

runtime = [r['identifier'] for r in json.loads(simctl('list', 'runtimes', '-j'))['runtimes'] if r['isAvailable'] and r['platform'] == 'iOS'][-1]
udid = simctl('create', 'hmux-sim-test', 'com.apple.CoreSimulator.SimDeviceType.iPhone-17', runtime)
print(runtime, udid)
try:
    simctl('boot', udid); simctl('bootstatus', udid); simctl('launch', udid, 'com.apple.Preferences'); time.sleep(4)
    t = time.time(); s = Stream(udid); m = s.next(5); i = info_of(m)
    report('first_info', i.get('height', 9999) <= 1400 and i['name'] == 'hmux-sim-test' and i['input'] and i['orientation'] == 0, f'{time.time() - t:.2f}s {i}')
    s.quiet(); about, jpeg = s.look(7)
    report('look_upright', jpeg[:2] == b'\xff\xd8' and about.get('n') == 7 and about.get('height') == 1000 and about['width'] < 1000 and size_of(jpeg) == (about['width'], 1000) and about['orientation'] == 0 and about['input'], about)
    s.quiet(); s.tap(.5, .45); report('a_tap_changes_the_picture', s.find(3, 2)); s.quiet(); shot('tap')
    simctl('terminate', udid, 'com.apple.Preferences'); simctl('launch', udid, 'com.apple.Preferences'); time.sleep(2); s.quiet()
    before = s.look(1)[1]; s.tap(.5, .45); t = time.time(); first = s.look(2)[1]; took = time.time() - t; time.sleep(1.5); later = s.look(3)[1]
    report('look_waits_for_a_tap_to_settle', differ(before, later) > 3 and differ(first, later) < 3, f'{took:.2f}s, from before {differ(before, later):.1f}, from later {differ(first, later):.1f}')
    time.sleep(1.5); s.quiet(); s.say(t='letgo'); t = time.time(); about, jpeg = s.look(8); took = time.time() - t
    report('look_without_recent_input_is_quick', about.get('n') == 8 and took < 1, f'{took:.2f}s')
    s.say(t='size', maxHeight=700); i = info_of(s.find(1, 2)); report('size', 0 < i.get('height', 0) <= 700, i.get('height')); s.quiet()
    s.say(t='video', on=False); time.sleep(.2); s.quiet(.1, 1); s.say(t='home'); report('no_video_while_off', s.next(1) is None)
    t = time.time(); about, jpeg = s.look(4); took = time.time() - t; report('look_while_video_is_off', about.get('n') == 4 and jpeg[:2] == b'\xff\xd8' and took < 3, f'{took:.2f}s')
    s.say(t='video', on=True); a, b = s.next(2), s.next(2); report('video_on_starts_in_full', a and a[0] == 1 and b and b[0] == 2); s.quiet()
    simctl('openurl', udid, 'https://example.com'); time.sleep(3); s.say(t='look', n=9); s.say(t='rotate'); i = info_of(s.find(1, 2)); report('rotate', i.get('orientation') == 270, i.get('orientation'))
    about, jpeg = s.still()
    report('look_is_turned_as_held_when_taken', about.get('n') == 9 and about.get('orientation') == 270 and about['width'] > about['height'] and size_of(jpeg) == (about['width'], about['height']), about); time.sleep(1.5); shot('rotated')
    about, jpeg = s.look(5)
    report('look_turned', about.get('width') == 1000 and about['height'] < 1000 and size_of(jpeg) == (1000, about['height']) and about['orientation'] == 270, about)
    if len(sys.argv) > 1: open(sys.argv[1] + '/look-turned.jpg', 'wb').write(jpeg)
    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Page); threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        simctl('openurl', udid, f'http://127.0.0.1:{server.server_port}/'); time.sleep(3); s.quiet(.1, .5)
        t = time.time(); about, jpeg = s.look(6); took = time.time() - t; shot('moving')
        report('look_never_settling', about.get('n') == 6 and 1.8 <= took <= 3, f'{took:.2f}s')
    finally:
        server.shutdown(); server.server_close()
    simctl('shutdown', udid); m = s.find(4, 3); report('shutdown_is_said', info_of(m).get('code') == 'shutdown', info_of(m))
finally:
    simctl('shutdown', udid, check=False); simctl('delete', udid)
print(f'{passed} passed, {failed} failed'); sys.exit(failed != 0)
