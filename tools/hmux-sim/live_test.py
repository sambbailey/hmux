"""Tests hmux-sim on a simulator of its own, hmux-sim-test, which it creates and deletes.
Run ./test.sh first. An argument is a folder that gets screenshots for looking at."""
import json, os, select, struct, subprocess, sys, time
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
        """(kind, payload), or None at the end or when `within` seconds are over."""
        end = time.time() + within
        while True:
            if len(self.buf) >= 4:
                n = struct.unpack('>I', self.buf[:4])[0]
                if len(self.buf) >= 4 + n:
                    m, self.buf = self.buf[4:4 + n], self.buf[4 + n:]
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
    s.quiet(); s.tap(.5, .45); report('a_tap_changes_the_picture', s.find(3, 2)); s.quiet(); shot('tap')
    s.say(t='size', maxHeight=700); i = info_of(s.find(1, 2)); report('size', 0 < i.get('height', 0) <= 700, i.get('height')); s.quiet()
    s.say(t='video', on=False); time.sleep(.2); s.quiet(.1, 1); s.say(t='home'); report('no_video_while_off', s.next(1) is None)
    s.say(t='video', on=True); a, b = s.next(2), s.next(2); report('video_on_starts_in_full', a and a[0] == 1 and b and b[0] == 2); s.quiet()
    simctl('openurl', udid, 'https://example.com'); time.sleep(3); s.say(t='rotate'); i = info_of(s.find(1, 2)); report('rotate', i.get('orientation') == 270, i.get('orientation')); time.sleep(1.5); shot('rotated')
    simctl('shutdown', udid); m = s.find(4, 3); report('shutdown_is_said', info_of(m).get('code') == 'shutdown', info_of(m))
finally:
    simctl('shutdown', udid, check=False); simctl('delete', udid)
print(f'{passed} passed, {failed} failed'); sys.exit(failed != 0)
