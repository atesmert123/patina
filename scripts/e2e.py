#!/usr/bin/env python3
"""End-to-end test: drives a debug build of Patina against a local web server.

Uses a throwaway home folder, so your own profile is never touched.
Usage: scripts/e2e.py [path to debug binary] [name filters, separated by commas]
Groups with different names can run at the same time, each has its own home folder.
A few tests build on earlier ones (the second space comes from settings_save), so name those too."""
import http.server, json, os, pathlib, shutil, subprocess, sys, tempfile, threading, time, traceback, urllib.parse

ROOT = pathlib.Path(__file__).resolve().parent.parent
BINARY = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / 'target/debug/patina')
ONLY = sys.argv[2] if len(sys.argv) > 2 else ''
PAGES = {
    '/a': '<title>Page A</title><a id=t target=_blank href=/b>new</a><a id=n href=/b>next</a><h1>Alpha beta alpha</h1>',
    '/b': '<title>Page B</title><p>bee</p>',
    '/popup': '<title>Opener</title><script>window.got=0;addEventListener("message",e=>got=e.data)</script>',
    '/child': '<title>Child</title><script>window.opener&&opener.postMessage("hi","*")</script>',
    '/spa': '<title>SPA</title>',
    '/form': '<title>Form</title><input id=i>',
    '/slot': '<title>Slot</title><div class="ad-slot" id=ad>ad</div>',
    '/slow': '<title>Slow</title>slow',
    '/evil': '<title>Evil</title>',
    '/hidden': '<title>Hidden</title><div class="ad_top_banner">ad</div><div class="promo-own">own</div><p id="ok">text</p>'
               '<img src="/adframe.jpg?1" onerror="this.dataset.r=1" id="own"><script>window.f="?";fetch("/own-blocked/x").then(()=>f="loaded",()=>f="blocked")</script>',
    '/own-blocked/x': 'x',
    '/ext': '<title>Ext</title><p>page</p>',
    '/ads': '<title>Ads</title><script>window.r="?"</script><script src="http://doubleclick.net/x.js" onload="r=\'loaded\'" onerror="r=\'blocked\'"></script>',
}


REQUESTS = []


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split('?')[0]
        REQUESTS.append((self.path, self.headers.get('Cookie') or ''))
        if path == '/drip':  # a download that takes about four seconds
            self.send_response(200)
            self.send_header('Content-Type', 'application/octet-stream')
            self.send_header('Content-Length', '400000')
            self.end_headers()
            try:
                for _ in range(40):
                    self.wfile.write(b'x' * 10000)
                    time.sleep(0.1)
            except OSError:
                pass
            return
        if path == '/slow':
            time.sleep(1.5)
        body, kind, code, extra = PAGES.get(path), 'text/html', 200, {}
        if path == '/file.bin':
            body, kind, extra = 'x' * 5000, 'application/octet-stream', {'Content-Disposition': 'attachment; filename="report.bin"'}
        if path.startswith('/long'):
            body = '<title>Long</title><div style="height:5000px">tall</div>'
        if body is None:
            body, code = '<title>Missing</title>not found', 404
        data = body.encode()
        self.send_response(code)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(data)))
        for key, value in extra.items():
            self.send_header(key, value)
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


class Patina:
    def __init__(self, home, *args):
        env = {k: v for k, v in os.environ.items() if not k.startswith('XDG_')}
        env.update(HOME=home, CFFIXED_USER_HOME=home, PATINA_DRIVER='1')
        self.env, self.answers, self.n = env, {}, 0
        self.process = subprocess.Popen([BINARY, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(os.path.join(home, 'stderr.log'), 'a'), text=True, env=env)
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            if line.startswith('#'):
                n, _, value = line[1:].partition(' ')
                try:
                    self.answers[int(n)] = json.loads(value)
                except ValueError:
                    self.answers[int(n)] = value.strip()

    def ask(self, command, timeout=8):
        self.n += 1
        n = self.n
        command = ' '.join(command.splitlines())  # one command per line
        self.process.stdin.write(f'{n} {command}\n')
        self.process.stdin.flush()
        end = time.time() + timeout
        while n not in self.answers:
            if self.process.poll() is not None:
                raise AssertionError(f'Patina exited with {self.process.returncode}')
            if time.time() > end:
                raise TimeoutError(f'no answer to: {command[:100]}')
            time.sleep(0.01)
        return self.answers.pop(n)

    def state(self):
        return self.ask('state')

    def js(self, script, view='active'):
        return self.ask(f'eval {view} {script}', 2)

    def ipc(self, message, view='chrome'):
        return self.ask(f'ipc {view} {message}')

    def action(self, name):
        return self.ask(f'action {name}')

    def active(self):
        s = self.state()
        return next(t for t in s['tabs'] if t['id'] == s['active'])

    def until(self, check, what, timeout=8):
        end = time.time() + timeout
        while True:
            try:
                value = check()
            except TimeoutError:  # a script sent while the page was being replaced
                value = None
            if value:
                return value
            if time.time() > end:
                raise AssertionError(f'timed out: {what}; active={json.dumps(self.active())} toolbar={self.js("document.title", "chrome")}')
            time.sleep(0.04)

    def go(self, url, title=None):
        self.ipc('navigate|' + urllib.parse.quote(url, safe=''))
        return self.until(lambda: (lambda t: t if not t['loading'] and (t['title'] == title if title else True) and (t['url'].split('#')[0] == url or title) else None)(self.active()), f'load {url}')

    def quit(self):
        self.ipc('x')
        subprocess.run([BINARY, 'quit'], env=self.env, timeout=10, capture_output=True)
        self.process.wait(timeout=8)


def fresh(home):
    folder = pathlib.Path(home, 'Library/Application Support/patina')
    folder.mkdir(parents=True, exist_ok=True)
    folder.joinpath('settings.json').write_text(json.dumps({'startup': 'NewTab', 'new_tab_opens_search': False}))
    return Patina(home)


TESTS = []


def test(f):
    TESTS.append(f)
    return f


@test
def starts_on_new_tab(p, base):
    t = p.until(lambda: (lambda t: t if t['live'] and not t['loading'] else None)(p.active()), 'new tab')
    assert t['url'] == 'patina://newtab', t
    assert p.js('typeof homeSettings') == 'object', p.js('document.title')
    assert p.js('document.querySelectorAll(".tab,[data-id]").length', 'chrome') >= 1


@test
def navigation_history_and_new_tab(p, base):
    p.go(base + '/a', 'Page A')
    p.js('document.getElementById("n").click()')
    p.until(lambda: p.active()['title'] == 'Page B', 'link')
    p.action('back')
    p.until(lambda: p.active()['title'] == 'Page A', 'back')
    p.action('back')
    p.until(lambda: p.active()['url'] == 'patina://newtab', 'back to the new tab page')
    p.until(lambda: p.js('typeof homeSettings') == 'object', 'new tab drawn again')
    p.action('forward')
    p.until(lambda: p.active()['title'] == 'Page A', 'forward')
    assert p.state()['history'] >= 2


@test
def blank_target_opens_tab(p, base):
    p.go(base + '/a', 'Page A')
    before = p.state()
    p.js('document.getElementById("t").click()')
    p.until(lambda: len(p.state()['tabs']) == len(before['tabs']) + 1 and p.active()['title'] == 'Page B', '_blank tab')
    p.action('close_tab')
    p.until(lambda: p.state()['active'] == before['active'], 'returns to the opener')
    p.action('reopen')
    p.until(lambda: p.active()['title'] == 'Page B' and not p.active()['loading'], 'reopened')


@test
def popup_keeps_opener_and_can_close(p, base):
    p.go(base + '/popup', 'Opener')
    opener = p.state()['active']
    p.js('window.w=window.open("/child");1')
    p.until(lambda: p.active()['title'] == 'Child', 'popup tab')
    p.until(lambda: p.js('window.got', opener) == 'hi', 'message from popup')
    p.js('window.close()')
    p.until(lambda: p.state()['active'] == opener, 'window.close()')


@test
def single_page_apps_update_address(p, base):
    p.go(base + '/spa', 'SPA')
    p.js('history.pushState({}, "", "/spa/deep?x=1");1')
    p.until(lambda: p.active()['url'].endswith('/spa/deep?x=1'), 'pushState address')


@test
def failures_show_an_error_page(p, base):
    for dead in ['http://127.0.0.1:9/x', 'http://127.0.0.1:59999/x']:  # refused by WebKit, refused by the system
        p.ipc('navigate|' + urllib.parse.quote(dead, safe=''))
        p.until(lambda: p.active()['error'] and p.active()['url'] == dead, f'error for {dead}')
    p.until(lambda: len(p.js('document.body?document.body.innerText:""') or '') > 20, 'error page text')
    p.go(base + '/a', 'Page A')
    assert p.active()['error'] is None


@test
def websites_cannot_command_the_browser(p, base):
    p.go(base + '/evil', 'Evil')
    before = p.state()
    for message in ['home-settings|{"bookmarks":[{"title":"x","url":"https://evil.test"}]}', 'extension-add|{"name":"x","code":"1"}', 'go|patina%3A%2F%2Fsettings', 'cd-run|{"history":true}', 'new', 'close|1',
                    'history-clear', 'settings|{"homepage":"https://evil.test"}', 'pref|https_first|0', 'menu|settings', 'shortcut|t', 'dl-open|%2Fetc%2Fhosts']:
        p.js(f'window.ipc.postMessage({json.dumps(message)});1')
    p.js('location.href="patina://settings";1')
    p.js('window.open("patina://settings");1')
    time.sleep(0.6)
    after = p.state()
    for key in ['bookmarks', 'history', 'active']:
        assert after[key] == before[key], (key, before[key], after[key])
    assert len(after['tabs']) == len(before['tabs']), 'tab count'
    assert p.active()['url'].endswith('/evil'), p.active()['url']
    files = list(pathlib.Path(p.env['HOME']).rglob('extensions/*'))
    assert not files, files
    # The page must not find anything about the profile either.
    assert p.js('Object.keys(window).filter(k=>/patina.*(allow|hist|book|setting)/i.test(k)).length') == 0


@test
def built_in_pages_open(p, base):
    for page in ['settings', 'history', 'downloads', 'bookmarks', 'shortcuts', 'extensions', 'clear-data', 'about']:
        p.ipc('navigate|' + urllib.parse.quote(f'patina://{page}'))
        p.until(lambda: p.active()['url'] == f'patina://{page}' and not p.active()['loading'], page)
        text = p.until(lambda: p.js('document.body?document.body.innerText.length:0'), f'{page} text')
        assert text > 30, (page, text)


@test
def settings_save(p, base):
    p.ipc('navigate|patina%3A%2F%2Fsettings')
    p.until(lambda: p.active()['url'] == 'patina://settings' and not p.active()['loading'], 'settings')
    p.js('window.ipc.postMessage("pref|bookmarks_bar|1");window.ipc.postMessage("space-add|{\\"name\\":\\"Work\\",\\"color\\":\\"#8ab4f8\\",\\"isolated\\":true}");1')
    path = pathlib.Path(p.env['HOME'], 'Library/Application Support/patina/settings.json')
    p.until(lambda: (lambda s: s.get('bookmarks_bar') and len(s['spaces']) == 2)(json.loads(path.read_text())), 'saved settings')
    p.js('window.ipc.postMessage("pref|bookmarks_bar|0");1')


@test
def spaces_isolate_cookies(p, base):
    p.go(base + '/a', 'Page A')
    p.js('document.cookie="who=personal";1')
    p.action('next_space')
    p.until(lambda: p.state()['space'] != 1, 'second space')
    p.go(base + '/b', 'Page B')
    assert 'who' not in (p.js('document.cookie') or ''), p.js('document.cookie')
    p.action('next_space')
    p.until(lambda: p.state()['space'] == 1, 'back to the first space')


@test
def private_tabs_leave_nothing(p, base):
    before = p.state()['history']
    p.action('private')
    p.until(lambda: p.active()['private'], 'private tab')
    p.go(base + '/b', 'Page B')
    assert 'who' not in (p.js('document.cookie') or '')
    assert p.state()['history'] == before
    p.action('close_tab')


@test
def sleeping_tabs_wake_up(p, base):
    p.go(base + '/long?s', 'Long')
    slept = p.state()['active']
    p.js('scrollTo(0,1500);1')
    time.sleep(0.4)  # WebKit reports the scroll position a little later
    p.action('new_tab')
    p.until(lambda: p.state()['active'] != slept, 'new tab')
    p.action('sleep_tab')
    p.until(lambda: not next(t for t in p.state()['tabs'] if t['id'] == slept)['live'], 'asleep')
    p.ipc(f'switch|{slept}')
    p.until(lambda: p.active()['live'] and not p.active()['loading'], 'awake')
    p.until(lambda: (p.js('scrollY') or 0) > 1000, 'scroll position restored')


@test
def groups_pins_and_moving(p, base):
    ids = []
    for path in ['/a', '/b', '/spa']:
        p.action('new_tab')
        p.go(base + path)
        ids.append(p.state()['active'])
    p.ipc(f'pin|{ids[2]}')
    order = [t['id'] for t in p.state()['tabs']]
    assert order[0] == ids[2], order
    p.ipc(f'move|{ids[1]}|{ids[0]}')
    order = [t['id'] for t in p.state()['tabs']]
    assert order.index(ids[1]) == order.index(ids[0]) - 1, order
    p.ipc(f'pin|{ids[2]}')


@test
def split_view(p, base):
    p.action('split')
    s = p.until(lambda: (lambda s: s if s['split'] else None)(p.state()), 'split')
    widths = [p.until(lambda: p.js('innerWidth', i), 'width of a half') for i in s['split']]
    assert all(100 < w < s['size'][0] * 0.6 for w in widths), widths
    p.action('split')
    p.until(lambda: not p.state()['split'], 'split closed')


@test
def pop_out_and_back_keeps_the_page(p, base):
    p.go(base + '/form', 'Form')
    tab = p.state()['active']
    p.js('document.getElementById("i").value="kept";1')
    p.action('popout_tab')
    p.until(lambda: p.state()['popouts'] == 1, 'popped out')
    assert p.js('document.getElementById("i").value', tab) == 'kept'
    p.ipc('popin', str((2**64 - 1) // 2 + tab))
    p.until(lambda: p.state()['popouts'] == 0, 'popped in')
    assert p.js('document.getElementById("i").value', tab) == 'kept'


@test
def suggestions_and_palette(p, base):
    p.ipc('suggest|Page')
    p.until(lambda: p.state()['overlay'] == 'Suggest' and p.state()['items'], 'suggestions')
    assert p.state()['items'][0]['kind'] == 'search', p.state()['items'][0]
    p.ipc('suggest-move|1')
    assert p.state()['selected'] == 1
    p.ipc('suggest-close')
    assert p.state()['overlay'] == 'Hidden'
    p.action('palette')
    p.until(lambda: p.state()['overlay'] == 'Palette', 'palette')
    p.ipc('ov|query|settings', 'overlay')
    items = p.state()['items']
    assert any(i['kind'] == 'action' and i['target'] == 'settings' for i in items), items
    p.ipc('ov|close', 'overlay')


@test
def find_in_page(p, base):
    p.go(base + '/a', 'Page A')
    p.ipc('find|alpha|1')
    p.until(lambda: '2' in str(p.js('document.body.innerText', 'chrome')), 'match count')
    p.ipc('find-close')


@test
def zoom_is_per_site(p, base):
    p.go(base + '/a', 'Page A')
    p.ipc('zoom-in')
    assert p.active()['zoom'] > 1.05
    p.go(base.replace('127.0.0.1', 'localhost') + '/b', 'Page B')
    assert abs(p.active()['zoom'] - 1) < 0.01, p.active()['zoom']
    p.go(base + '/b', 'Page B')
    p.until(lambda: p.active()['zoom'] > 1.05, 'remembered zoom')
    p.ipc('zoom-reset')


@test
def downloads_are_saved(p, base):
    p.go(base + '/a', 'Page A')
    p.js('location.href="/file.bin";1')
    d = p.until(lambda: next((d for d in p.state()['downloads'] if d['status'] == 'Complete'), None), 'download')
    file = pathlib.Path(d['path'])
    assert file.name == 'report.bin' and file.stat().st_size == 5000, d
    assert str(file).startswith(p.env['HOME']), d
    flags = subprocess.run(['xattr', str(file)], capture_output=True, text=True).stdout
    assert sys.platform != 'darwin' or 'com.apple.quarantine' in flags, flags
    assert p.active()['error'] is None and not p.active()['loading'], p.active()


@test
def ad_blocking(p, base):
    p.until(lambda: len(p.state()['blockers']) == 4, 'block lists', 40)
    p.go(base + '/ads', 'Ads')
    p.until(lambda: p.js('window.r') == 'blocked', 'blocked ad script')
    # Ads that belong to the page itself are hidden by WebKit, from the lists.
    shown = 'getComputedStyle(document.querySelector("%s")).display'
    p.go(base + '/hidden', 'Hidden')
    assert p.js(shown % '.ad_top_banner') == 'none' and p.js(shown % '#ok') == 'block' and p.js(shown % '.promo-own') == 'block'
    p.until(lambda: p.js('window.f') == 'loaded', 'an ordinary address')
    # Someone's own filters.
    p.ipc('navigate|patina%3A%2F%2Fsettings%2Fadblock')
    p.until(lambda: p.active()['url'].startswith('patina://settings') and not p.active()['loading'], 'settings')
    p.js("(()=>{const t=document.getElementById('own-filters');t.value='! mine\\n##.promo-own\\n/own-blocked/*\\nbad line here';t.dispatchEvent(new Event('input'));document.getElementById('own-filters-save').click()})();1")
    p.until(lambda: len(p.state()['blockers']) == 5, 'own filters')
    p.go(base + '/hidden?2', 'Hidden')
    assert p.js(shown % '.promo-own') == 'none'
    p.until(lambda: p.js('window.f') == 'blocked', 'own blocked address')
    p.ipc('adblock-site-toggle')
    time.sleep(0.3)
    p.until(lambda: p.js(shown % '.ad_top_banner') == 'block' and p.js('window.f') == 'loaded', 'paused')
    p.ipc('adblock-site-toggle')
    time.sleep(0.3)
    p.until(lambda: p.js(shown % '.ad_top_banner') == 'none', 'on again')


@test
def screenshot_and_pdf(p, base):
    p.go(base + '/long?shot', 'Long')
    count = len(p.state()['downloads'])
    p.action('screenshot_full')
    p.until(lambda: len(p.state()['downloads']) == count + 1, 'screenshot')
    p.action('save_pdf')
    p.until(lambda: len(p.state()['downloads']) == count + 2, 'pdf')
    kinds = [pathlib.Path(d['path']).read_bytes()[:4] for d in p.state()['downloads'][-2:]]
    assert kinds == [b'\x89PNG', b'%PDF'], kinds


@test
def second_start_hands_over(p, base):
    before = len(p.state()['tabs'])
    subprocess.run([BINARY, base + '/b'], env=p.env, timeout=10, check=True)
    p.until(lambda: len(p.state()['tabs']) == before + 1, 'tab from the command line')


def shown(p):
    return p.js('document.getElementById("omni").dataset.kind+" "+document.getElementById("address").value', 'chrome') or ''


@test
def pending_addresses_are_not_shown(p, base):
    other = base.replace('127.0.0.1', 'localhost') + '/slow'
    p.go(base + '/evil', 'Evil')
    before = p.state()['history']
    p.js(f'location={json.dumps(other)};setTimeout(()=>stop(),300);1')
    end = time.time() + 1
    while time.time() < end:
        assert 'localhost' not in p.active()['url'], p.active()['url']
        time.sleep(0.03)
    assert p.js('document.title') == 'Evil' and p.state()['history'] == before
    # The same through a pop-up that the page writes into.
    p.js(f'w=window.open({json.dumps(other)});setTimeout(()=>{{w.document.body.innerHTML="fake";w.stop()}},100);1')
    p.until(lambda: p.active()['title'] != 'Evil' or p.active()['url'] == 'about:blank', 'pop-up')
    end = time.time() + 1
    while time.time() < end:
        assert 'localhost' not in p.active()['url'], p.active()['url']
        time.sleep(0.03)
    assert 'about:blank' in shown(p) and 'newtab' not in shown(p), shown(p)
    p.action('close_tab')


@test
def stopping_restores_the_address(p, base):
    p.go(base + '/a', 'Page A')
    p.ipc('navigate|' + urllib.parse.quote(base + '/slow', safe=''))
    p.until(lambda: p.active()['url'].endswith('/slow'), 'typed address while loading')
    p.action('stop')
    p.until(lambda: p.active()['url'].endswith('/a') and not p.active()['loading'], 'old address after stop')


@test
def blob_pages_are_not_ours(p, base):
    p.go(base + '/evil', 'Evil')
    p.js('location=URL.createObjectURL(new Blob(["<title>Blob</title>x"],{type:"text/html"}));1')
    p.until(lambda: p.active()['title'] == 'Blob', 'blob page')
    p.until(lambda: shown(p).startswith('insecure blob:'), 'kind of a blob page')


@test
def isolated_spaces_do_not_leak_icons(p, base):
    p.go(base + '/a', 'Page A')
    p.js('document.cookie="who=personal";1')
    p.action('next_space')
    p.until(lambda: p.state()['space'] != 1, 'second space')
    p.go(base + '/b', 'Page B')
    p.js(f'window.ipc.postMessage("favicon|"+encodeURIComponent("{base}/fav?uid=isolated"));1')
    time.sleep(0.5)
    assert not [r for r in REQUESTS if 'uid=isolated' in r[0]], 'the toolbar fetched the icon'
    # Clearing from here must also reach the normal cookies, even without an open normal tab.
    p.ipc('navigate|patina%3A%2F%2Fclear-data')
    p.until(lambda: p.active()['url'] == 'patina://clear-data' and not p.active()['loading'], 'clear page')
    p.js('window.ipc.postMessage("cd-run|{\\"site\\":true}");1')
    p.until(lambda: 'Deleted' in (p.js('document.body.innerText') or ''), 'cleared')
    p.action('next_space')
    p.until(lambda: p.state()['space'] == 1, 'first space')
    p.go(base + '/b?after', 'Page B')
    assert 'who' not in (p.js('document.cookie') or '')


@test
def private_pages_cannot_save_anything(p, base):
    p.action('private')
    p.until(lambda: p.active()['private'], 'private tab')
    p.go(base + '/evil', 'Evil')
    p.js('window.ipc.postMessage(\'reader-prefs|{"theme":"dark","font":"SECRET","width":"wide","size":20}\');1')
    p.ipc('zoom-in')
    assert p.active()['zoom'] > 1.05
    time.sleep(1.3)
    text = pathlib.Path(p.env['HOME'], 'Library/Application Support/patina/settings.json').read_text()
    assert 'SECRET' not in text and '"127.0.0.1":1.1' not in text
    p.action('close_tab')


@test
def paused_sites_stay_secret(p, base):
    p.go(base + '/evil', 'Evil')
    p.js('window.seen=[];const s=Array.prototype.some;Array.prototype.some=function(){seen.push(JSON.stringify(this));return s.apply(this,arguments)};1')
    p.ipc('adblock-site-toggle')
    p.until(lambda: not p.active()['loading'], 'reloaded')
    p.js('window.seen=[];const s=Array.prototype.some;Array.prototype.some=function(){seen.push(JSON.stringify(this));return s.apply(this,arguments)};1')
    p.ipc('adblock-toggle')
    p.ipc('adblock-toggle')
    time.sleep(0.3)
    assert '127.0.0.1' not in (p.js('seen.join()') or ''), p.js('seen.join()')
    p.ipc('adblock-site-toggle')


@test
def deleting_a_space_deletes_its_data(p, base):
    path = pathlib.Path(p.env['HOME'], 'Library/Application Support/patina/settings.json')
    time.sleep(1)
    space = next(s for s in json.loads(path.read_text())['spaces'] if s['isolated'])
    p.ipc('navigate|patina%3A%2F%2Fsettings')
    p.until(lambda: p.active()['url'] == 'patina://settings' and not p.active()['loading'], 'settings')
    p.js(f'window.ipc.postMessage("space-remove|{space["id"]}");1')
    p.until(lambda: (lambda s: len(s['spaces']) == 1 and not s['stores_to_remove'])(json.loads(path.read_text())), 'cookie jar removed', 15)
    folder = pathlib.Path(p.env['HOME'], 'Library/WebKit/patina/WebsiteDataStore')
    left = [f for f in folder.rglob('*') if f.is_file()] if folder.exists() else []
    assert not left, left


@test
def quick_built_in_pages_do_not_hang(p, base):
    p.action('new_tab')
    p.ipc('navigate|patina%3A%2F%2Fsettings')
    p.ipc('navigate|patina%3A%2F%2Fhistory')
    p.until(lambda: p.active()['url'] == 'patina://history' and not p.active()['loading'], 'second built-in page')
    p.until(lambda: (p.js('document.body.innerText.length') or 0) > 20, 'its text')


@test
def sleeping_keeps_logins_and_text(p, base):
    p.action('private')
    p.until(lambda: p.active()['private'], 'private tab')
    p.go(base + '/form', 'Form')
    private = p.state()['active']
    p.js('document.cookie="login=1";1')
    p.action('new_tab')
    p.go(base + '/form', 'Form')
    typed = p.state()['active']
    p.js('document.getElementById("i").value="unsaved";1')
    p.action('new_tab')
    p.action('sleep_others')
    live = lambda i: next(t for t in p.state()['tabs'] if t['id'] == i)['live']
    p.until(lambda: not live(private), 'private tab asleep')
    assert live(typed) and p.js('document.getElementById("i").value', typed) == 'unsaved'
    p.ipc(f'switch|{private}')
    p.until(lambda: p.active()['title'] == 'Form' and not p.active()['loading'], 'awake')
    p.until(lambda: 'login=1' in (p.js('document.cookie') or ''), 'still signed in')
    p.action('close_tab')


@test
def pausing_the_blocker_works_in_the_same_tab(p, base):
    p.go(base + '/slot', 'Slot')
    display = lambda: p.js('getComputedStyle(document.getElementById("ad")).display')
    p.until(lambda: display() == 'none', 'hidden ad')
    p.ipc('adblock-site-toggle')
    p.until(lambda: not p.active()['loading'] and display() == 'block', 'visible while paused')
    p.ipc('adblock-site-toggle')
    p.until(lambda: not p.active()['loading'] and display() == 'none', 'hidden again')


@test
def site_permissions_reach_open_tabs(p, base):
    p.go(base + '/a', 'Page A')
    native = lambda: '[native code]' in (p.js('String(navigator.geolocation.getCurrentPosition)') or '')
    assert native()
    p.ipc('menu')
    p.ipc('site-perm|location|block', 'menu')
    p.ipc('menu')
    p.action('reload')
    p.until(lambda: not p.active()['loading'] and not native(), 'location blocked after reload')
    p.ipc('site-perm|location|ask', 'menu')
    p.action('reload')
    p.until(lambda: not p.active()['loading'] and native(), 'allowed to ask again')


@test
def error_pages_survive_history_and_popups(p, base):
    dead = 'http://127.0.0.1:59999/x'
    p.go(base + '/a', 'Page A')
    p.ipc('navigate|' + urllib.parse.quote(dead, safe=''))
    p.until(lambda: p.active()['error'] and 'connect' in (p.js('document.body.innerText') or ''), 'error')
    p.go(base + '/b', 'Page B')
    p.action('back')
    p.until(lambda: p.active()['error'] and p.active()['url'] == dead, 'error page after Back')
    p.action('close_tab')
    p.action('reopen')
    p.until(lambda: p.active()['url'] == dead and p.active()['error'], 'reopened and tried again')
    p.go(base + '/a', 'Page A')
    p.js(f'window.open({json.dumps(dead)});1')
    p.until(lambda: p.active()['error'] and p.active()['url'] == dead and not p.active()['loading'], 'failed pop-up')
    p.until(lambda: 'connect' in (p.js('document.body.innerText') or ''), 'its error page')
    p.action('close_tab')


@test
def typing_with_the_menu_open_keeps_focus(p, base):
    p.ipc('menu')
    p.action('focus_address')
    p.ipc('suggest|x')
    assert not p.state()['menu']
    assert p.js('document.activeElement.id', 'chrome') == 'address'
    p.ipc('suggest-close')


@test
def find_works_in_popped_out_windows(p, base):
    p.go(base + '/a', 'Page A')
    tab = p.state()['active']
    p.action('popout_tab')
    p.until(lambda: p.state()['popouts'] == 1, 'popped out')
    bar = str((2**64 - 1) // 2 + tab)
    p.ipc('find|alpha|1', bar)
    p.until(lambda: p.js('document.getElementById("find-count").textContent', bar) is not None, 'count shown')
    p.ipc('popin', bar)
    p.until(lambda: p.state()['popouts'] == 0, 'popped in')


@test
def equal_downloads_are_kept_apart(p, base):
    p.go(base + '/a', 'Page A')
    p.js('location="/drip";setTimeout(()=>location="/drip",400);1')
    rows = lambda: [d for d in p.state()['downloads'] if d['url'].endswith('/drip')]
    p.until(lambda: len(rows()) == 2, 'two downloads')
    p.ipc('navigate|patina%3A%2F%2Fdownloads')
    p.until(lambda: p.active()['url'] == 'patina://downloads' and not p.active()['loading'], 'downloads page')
    first = p.state()['live_downloads'][0]
    p.js(f'window.ipc.postMessage("dl-cancel|{first}");1')
    p.until(lambda: sorted(d['status'] for d in rows()) == ['Cancelled', 'Complete'], 'one cancelled, one complete')
    done, gone = sorted(rows(), key=lambda d: d['status'], reverse=True)
    assert pathlib.Path(done['path']).stat().st_size == 400000 and not pathlib.Path(gone['path']).exists(), rows()


@test
def own_themes_reach_everything(p, base):
    picture = "(()=>{const c=document.createElement('canvas');c.width=c.height=40;const x=c.getContext('2d');x.fillStyle='#204080';x.fillRect(0,0,40,40);return c.toDataURL('image/jpeg')})()"
    folder = pathlib.Path(p.env['HOME'], 'Library/Application Support/patina')
    saved = lambda: json.loads((folder / 'settings.json').read_text())
    background = lambda view='active': p.js('getComputedStyle(document.body).backgroundColor', view)
    def settings():
        p.ipc('navigate|patina%3A%2F%2Fsettings%2Fappearance')
        p.until(lambda: p.active()['url'].startswith('patina://settings') and not p.active()['loading'] and p.js('document.querySelectorAll("#themes button").length'), 'settings')
    def new_tab():
        p.ipc('navigate|patina%3A%2F%2Fnewtab')
        p.until(lambda: p.active()['url'] == 'patina://newtab' and not p.active()['loading'] and p.js('typeof openCustomizer') == 'function', 'new tab')
    settings()
    p.js('document.getElementById("theme-new").click();1')
    p.js("(()=>{const b=atob(%s.split(',')[1]),a=new Uint8Array(b.length);for(let i=0;i<b.length;i++)a[i]=b.charCodeAt(i);const t=new DataTransfer();t.items.add(new File([a],'x.jpg',{type:'image/jpeg'}));const f=document.getElementById('te-file');f.files=t.files;f.dispatchEvent(new Event('change'))})();1" % picture)
    p.until(lambda: 'data:image' in p.js('document.getElementById("tp").style.getPropertyValue("--e-image")'), 'preview')
    time.sleep(0.3)  # the colors of the picture arrive after it
    p.js("for (const [id,v] of [['te-bg','#102030'],['te-fg','#f0f0ff'],['te-accent','#ff8800']]) { const e=document.getElementById(id); e.value=v; e.dispatchEvent(new Event('input')); } document.getElementById('te-name').value='<b>Night</b>'; document.getElementById('te-save').click();1")
    theme = p.until(lambda: next(iter(saved().get('custom_themes', [])), None), 'saved theme')
    assert theme['name'] == '<b>Night</b>' and theme['wallpaper'] and (folder / 'themes' / theme['id']).exists(), theme
    p.until(lambda: p.js('document.querySelector("#themes .on")?.textContent') == '<b>Night</b>', 'chosen in Settings')
    p.until(lambda: p.js('document.body.style.getPropertyValue("--surface")', 'chrome') == '#102030', 'toolbar color')
    new_tab()
    p.until(lambda: p.js('document.body.dataset.wallpaper') == 'custom', 'wallpaper of the theme')
    # Another theme from the New Tab page, while its panel is open; and back.
    p.js('openCustomizer();1')
    pick = lambda name: p.js('[...document.querySelectorAll("#themes button")].find(b=>b.title===%s).click();1' % json.dumps(name))
    pick('Light')
    p.until(lambda: p.js('document.body.dataset.wallpaper') == 'theme' and p.js('document.body.dataset.tone') == 'light', 'light page')
    assert p.js('document.body.hasAttribute("data-light")', 'chrome')
    # The page and the toolbar have the same color.
    surface = p.js('document.body.style.getPropertyValue("--surface")', 'chrome')
    p.until(lambda: background() == 'rgb(%d, %d, %d)' % tuple(int(surface[i:i + 2], 16) for i in (1, 3, 5)), 'color of the page')
    pick('<b>Night</b>')
    p.until(lambda: p.js('document.body.dataset.wallpaper') == 'custom', 'back again')
    # Removing it removes the picture too.
    settings()
    p.js('window.ipc.postMessage("theme-remove|%s");1' % theme['id'])
    p.until(lambda: not saved()['custom_themes'] and not (folder / 'themes' / theme['id']).exists(), 'removed')
    p.until(lambda: p.js('document.body.style.getPropertyValue("--surface")', 'chrome') != '#102030', 'built-in theme')
    for bad in ('{"name":"x","bg":"red;}","fg":"#ffffff","accent":"#ffffff"}', '{"id":"custom-../../../x","name":"x","bg":"#000000","fg":"#ffffff","accent":"#ffffff"}'):
        p.js('window.ipc.postMessage(%s);1' % json.dumps('theme-save|' + bad))
    p.ipc('x')
    assert not saved()['custom_themes']


@test
def pages_have_round_corners(p, base):
    p.go(base + '/b', 'Page B')
    width = p.state()['size'][0]
    p.until(lambda: p.js('innerWidth') == width - 12, 'inset page')
    assert p.js('document.body.hasAttribute("data-framed")', 'chrome')
    p.ipc('navigate|patina%3A%2F%2Fsettings%2Fappearance')
    p.until(lambda: p.active()['url'].startswith('patina://settings') and not p.active()['loading'], 'settings')
    toggle = 'document.querySelector("[data-chrome=frame]")'
    p.until(lambda: p.js(toggle + '.checked'), 'switch')
    p.js(toggle + '.click();1')
    p.until(lambda: p.js('innerWidth') == width and not p.js('document.body.hasAttribute("data-framed")', 'chrome'), 'whole width')
    p.js(toggle + '.click();1')
    p.until(lambda: p.js('innerWidth') == width - 12, 'inset again')


def profile_app(home, *args):
    p = Patina(home, *args)
    p.until = lambda check, what, timeout=8: wait_for(check, what, timeout)
    return p


def wait_for(check, what, timeout=8):
    end = time.time() + timeout
    while time.time() < end:
        value = check()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError('timed out: ' + what)


def profiles_are_separate(home, base):
    folder = pathlib.Path(home, 'Library/Application Support/patina')
    registry = lambda: json.loads(folder.joinpath('profiles.json').read_text())
    named = lambda name: next(x for x in registry()['profiles'] if x['name'] == name)
    cookies = lambda path: [c for q, c in REQUESTS if q == path]
    p = profile_app(home)
    others = []
    try:
        # One profile: no question at the start, and its data stays where it always was.
        p.until(lambda: p.ask('profiles')['browser'], 'browser')
        assert p.ask('profiles')['active'] == 'default' and p.ask('profiles')['dir'] == str(folder)
        Patina.go(p, base + '/a', 'Page A')
        p.js('document.cookie="who=main;max-age=9999;path=/";1')

        # Make a customised profile in the profile window.
        p.action('profiles')
        p.until(lambda: p.ask('profiles')['picker'], 'profile window')
        assert p.js('document.querySelectorAll("#grid .card").length', 'picker') == 2
        p.js('document.getElementById("add").click();1', 'picker')
        assert p.js('document.getElementById("name").value', 'picker') == 'Profile 2'
        p.js('document.getElementById("name").value="";document.getElementById("name").dispatchEvent(new Event("input"));document.getElementById("save").click();1', 'picker')
        assert 'name' in p.js('document.getElementById("problem").textContent', 'picker')
        p.js("""(()=>{const n=document.getElementById('name');n.value='Work <b>';n.dispatchEvent(new Event('input'));
            document.querySelector('[data-v=rocket]').click();document.querySelector('[data-field=shape] [data-v=rounded]').click();
            document.querySelector('#colors [data-v="#c96a4b"]').click();document.getElementById('tint').click();
            document.getElementById('theme').value='ocean';document.getElementById('save').click()})();1""", 'picker')
        p.until(lambda: p.js('document.querySelectorAll("#grid .card").length', 'picker') == 3, 'new card')
        work = named('Work <b>')
        assert (work['icon'], work['shape'], work['color'], work['tint']) == ('rocket', 'rounded', '#c96a4b', True), work
        assert json.loads((folder / 'profiles' / work['id'] / 'settings.json').read_text())['home']['theme'] == 'ocean'
        assert p.js('document.querySelectorAll("#grid b").length', 'picker') == 0

        # A photo is cut square and kept with the profile; the noise makes it as large as it gets.
        p.js("""(()=>{edit('%s');const c=document.createElement('canvas');c.width=700;c.height=400;const x=c.getContext('2d'),d=x.createImageData(700,400);
            for(let i=0;i<d.data.length;i++)d.data[i]=i%%4===3?255:Math.random()*256;x.putImageData(d,0,0);
            c.toBlob(b=>{const t=new DataTransfer();t.items.add(new File([b],'me.png',{type:'image/png'}));const f=document.getElementById('file');f.files=t.files;f.dispatchEvent(new Event('change'))})})();1""" % work['id'], 'picker')
        p.until(lambda: p.js('document.querySelector("#preview img")!==null', 'picker'), 'photo preview')
        p.js('document.getElementById("save").click();1', 'picker')
        p.until(lambda: named('Work <b>')['image'].startswith('data:image/') and named('Work <b>')['avatar'] == 'image', 'photo saved')
        p.until(lambda: not p.js('document.getElementById("editor").open', 'picker'), 'editor closed')

        # Its own window: other cookies, no history, other settings.
        w = profile_app(home, '--profile', work['id'])
        others.append(w)
        w.until(lambda: w.ask('profiles')['browser'] and w.active()['live'], 'second browser')
        assert w.ask('profiles')['active'] == work['id'] and w.state()['history'] == 0
        Patina.go(w, base + '/b?work', 'Page B')
        assert cookies('/b?work') == [''], cookies('/b?work')
        w.js('document.cookie="who=work;max-age=9999;path=/";1')
        Patina.go(p, base + '/b?main', 'Page B')
        assert cookies('/b?main') == ['who=main'], cookies('/b?main')
        w.until(lambda: w.js('document.querySelector("#profile .avatar")!==null&&document.getElementById("profile").title', 'chrome') == 'Profile: Work <b>', 'toolbar picture')

        # Clearing one profile's data leaves the other's alone.
        w.ipc('navigate|patina%3A%2F%2Fclear-data')
        w.until(lambda: w.active()['url'] == 'patina://clear-data' and not w.active()['loading'], 'clear data page')
        w.js('window.ipc.postMessage("cd-run|"+JSON.stringify({site:true}));1')
        w.until(lambda: 'Deleted' in (w.js('document.getElementById("msg").textContent') or ''), 'cleared')
        Patina.go(w, base + '/b?work2', 'Page B')
        Patina.go(p, base + '/b?main2', 'Page B')
        assert cookies('/b?work2') == [''] and cookies('/b?main2') == ['who=main'], (cookies('/b?work2'), cookies('/b?main2'))

        # A guest sees nothing and leaves nothing.
        g = profile_app(home, '--guest')
        others.append(g)
        g.until(lambda: g.ask('profiles')['browser'] and g.active()['live'], 'guest')
        guest = pathlib.Path(g.ask('profiles')['dir'])
        assert g.ask('profiles')['guest'] and g.state()['history'] == 0 and guest.exists()
        Patina.go(g, base + '/b?guest', 'Page B')
        assert cookies('/b?guest') == [''], cookies('/b?guest')
        g.ask('quit')
        g.process.wait(timeout=8)
        assert not guest.exists(), 'guest folder left behind'

        # What an extension saves belongs to the profile and goes with it.
        source = pathlib.Path(home, 'tester-w')
        source.mkdir()
        for name, text in EXTENSION.items():
            (source / name).write_text(text)
        w.ask('install ' + str(source))
        w.until(lambda: w.ask('extensions')[0]['ready'], 'extension')
        Patina.go(w, base + '/ext?w', 'Ext')
        saved = lambda: [x for x in pathlib.Path(home, 'Library/WebKit').rglob('WebExtensions/*') if x.name.replace('-', '').lower() == work['id']]
        w.until(saved, 'saved extension data')
        assert p.ask('extensions') == []

        # Reordering, then deleting the open profile closes it and removes everything.
        p.ask('ipc picker move|%s|default' % work['id'])
        p.until(lambda: registry()['profiles'][0]['id'] == work['id'], 'moved')
        p.ask('ipc picker delete|default')
        p.ask('ipc picker delete|' + work['id'])
        w.process.wait(timeout=10)
        p.until(lambda: len(registry()['profiles']) == 1 and not (folder / 'profiles' / work['id']).exists(), 'deleted')
        p.until(lambda: not registry()['stores_to_remove'], 'cookies deleted', 12)
        assert not saved() and (folder / 'settings.json').exists()
    finally:
        for other in others:
            if other.process.poll() is None:
                other.process.kill()
        if p.process.poll() is None:
            p.quit()


def the_profile_window_opens_first(home, base):
    folder = pathlib.Path(home, 'Library/Application Support/patina')
    other = '0123456789abcdef0123456789abcdef'
    list_file = folder / 'profiles.json'
    # With one profile the window stays away until it is asked for, and that can be changed there.
    p = profile_app(home, '--profiles')
    try:
        p.until(lambda: p.ask('profiles')['picker'] and p.js('document.querySelectorAll("#grid .face").length', 'picker'), 'profile window')
        assert p.js('document.getElementById("startup-row").offsetHeight>0 && !document.getElementById("startup").checked', 'picker')
        p.js('document.getElementById("startup").click();1', 'picker')
        p.until(lambda: list_file.exists() and json.loads(list_file.read_text()).get('show_alone'), 'turned on')
        p.ask('quit')
        p.process.wait(timeout=8)
        p = profile_app(home)
        p.until(lambda: p.ask('profiles')['picker'], 'profile window with one profile')
        assert not p.ask('profiles')['browser']
    finally:
        p.process.kill()
        p.process.wait()
    list_file.write_text(json.dumps({'profiles': [{'id': 'default', 'name': 'Profile 1'}, {'id': other, 'name': 'Profile 2'}], 'last': 'default'}))
    p = profile_app(home)
    try:
        p.until(lambda: p.ask('profiles')['picker'], 'profile window')
        assert not p.ask('profiles')['browser']
        # Guest mode from here.
        g = profile_app(home, '--profiles')
        assert g.process.wait(timeout=8) == 0, 'a second profile window'
        p.js('document.getElementById("guest").click();1', 'picker')
        p.until(lambda: p.ask('profiles')['browser'], 'guest browser')
        assert p.ask('profiles')['guest'] and not p.ask('profiles')['picker']
        guest = pathlib.Path(p.ask('profiles')['dir'])
        p.ask('quit')
        p.process.wait(timeout=8)
        assert not guest.exists()
        p = profile_app(home)
        p.until(lambda: p.ask('profiles')['picker'], 'profile window again')
        # A later start does not open a second one; its address waits for the choice.
        assert subprocess.run([BINARY, base + '/b?waited'], env=p.env, timeout=8, stdin=subprocess.DEVNULL).returncode == 0
        p.js('[...document.querySelectorAll("#grid .face")].find(f=>f.textContent.includes("Profile 2")).click();1', 'picker')
        p.until(lambda: p.ask('profiles')['browser'], 'browser')
        assert p.ask('profiles')['active'] == other and not p.ask('profiles')['picker']
        p.until(lambda: any(t['url'].endswith('/b?waited') for t in p.state()['tabs']), 'the waiting address')
        p.until(lambda: json.loads(list_file.read_text())['last'] == other, 'remembered')
        subprocess.run([BINARY, '--profile', 'profile 2', 'quit'], env=p.env, timeout=10, capture_output=True)
        p.process.wait(timeout=8)
        # Turned off: straight to the profile used last.
        data = json.loads(list_file.read_text())
        data['show_on_startup'] = False
        list_file.write_text(json.dumps(data))
        p = profile_app(home)
        p.until(lambda: p.ask('profiles')['browser'], 'browser')
        assert p.ask('profiles')['active'] == other
        assert subprocess.run([BINARY, '--profile', 'nobody'], env=p.env, timeout=8, capture_output=True).returncode != 0
        # Resetting the first profile must not touch the others.
        (folder / 'profiles' / other / 'keep.txt').write_text('x')
        subprocess.run([BINARY, 'reset'], env=p.env, timeout=30, input='y\n', text=True, capture_output=True, check=True)
        assert not (folder / 'settings.json').exists()
        assert (folder / 'profiles' / other / 'keep.txt').exists() and list_file.exists()
        assert p.process.poll() is None
    finally:
        if p.process.poll() is None:
            p.process.kill()
            p.process.wait()
        list_file.unlink(missing_ok=True)


def restore_after_crash(home, base):
    p = Patina(home)
    p.until(lambda: p.active()['live'], 'start')
    p.go(base + '/a', 'Page A')
    time.sleep(1.5)
    p.process.kill()
    p.process.wait()
    p = Patina(home)
    s = p.until(lambda: (lambda s: s if s['tabs'] else None)(p.state()), 'restart')
    assert any(t['url'] == base + '/a' for t in s['tabs']), s['tabs']
    assert sum(t['live'] for t in s['tabs']) <= 1, 'restored tabs must stay asleep'
    p.quit()


EXTENSION = {
    'manifest.json': json.dumps({
        'manifest_version': 3, 'name': 'Tester', 'version': '1.0', 'permissions': ['storage', 'tabs', 'scripting', 'notifications', 'idle', 'privacy'], 'commands': {'mark': {'suggested_key': {'default': 'Alt+Shift+Y'}, 'description': 'Mark'}}, 'host_permissions': ['http://127.0.0.1/*'],
        'background': {'scripts': ['background.js'], 'service_worker': 'background.js'}, 'action': {'default_popup': 'popup.html', 'default_title': 'Test it'}, 'options_ui': {'page': 'options.html'},
        'content_scripts': [{'matches': ['http://127.0.0.1/*'], 'js': ['content.js'], 'run_at': 'document_start'}],
    }),
    'content.js': "document.documentElement.dataset.ext=typeof chrome.runtime.id;chrome.runtime.sendMessage({ask:'state'}).then(a=>document.documentElement.dataset.answer=JSON.stringify(a))",
    'background.js': """let marks=0,late=0;chrome.commands.onCommand.addListener(c=>{if(c==='mark')marks++});
        setTimeout(()=>{chrome.tabs.onUpdated.addListener(()=>{});chrome.windows.onRemoved.addListener(()=>{});late=1},600);
        chrome.notifications.onClicked.addListener(()=>{});chrome.idle.onStateChanged.addListener(()=>{});chrome.privacy.network.webRTCIPHandlingPolicy.get({},()=>{});
        chrome.runtime.onMessage.addListener((m,s,reply)=>{if(m.ask==='marks')reply({marks,late})});
        chrome.runtime.onMessage.addListener((m,s,reply)=>{if(m.ask==='marks')return;(async()=>{
        if(m.ask==='open'){const t=await chrome.tabs.create({url:m.url,active:false});return reply({id:typeof t.id})}
        const {n=0}=await chrome.storage.local.get('n');await chrome.storage.local.set({n:n+1});
        chrome.action.setBadgeText({text:String(n+1)});
        const tabs=await chrome.tabs.query({currentWindow:true});reply({n:n+1,from:!!s.tab,urls:tabs.map(t=>t.url).filter(Boolean)})})();return true});""",
    'popup.html': '<!doctype html><title>Popup</title><body style="width:200px;height:90px">hello<script src="popup.js"></script>',
    'popup.js': "chrome.tabs.query({active:true,currentWindow:true}).then(t=>{document.body.dataset.url=t[0]&&t[0].url})",
    'options.html': '<!doctype html><title>Tester options</title><p>options</p><script src="options.js"></script>',
    'options.js': "chrome.storage.local.get('n').then(v=>{document.title='Options '+(v.n>0)})",
}


def extensions_run(home, base):
    source = pathlib.Path(home, 'tester')
    source.mkdir()
    for name, text in EXTENSION.items():
        (source / name).write_text(text)
    p = profile_app(home)
    try:
        p.until(lambda: p.ask('profiles')['browser'] and p.active()['live'], 'browser')
        Patina.go(p, base + '/ext', 'Ext')
        assert p.js('document.documentElement.dataset.ext') is None
        assert p.ask('install ' + str(source)) == {'Ok': 'Tester'}
        extension = p.until(lambda: next((e for e in p.ask('extensions') if e['ready']), None), 'extension')
        assert not extension['problem'], extension
        # It works in a tab that was open before.
        answer = lambda: json.loads(p.js('document.documentElement.dataset.answer') or 'null')
        Patina.go(p, base + '/ext?2', 'Ext')
        p.until(answer, 'answer of the background page')
        assert answer()['n'] == 1 and answer()['from'] and base + '/ext?2' in answer()['urls'], answer()
        p.until(lambda: p.js('document.querySelector("#extensions .badge")?.textContent', 'chrome') == '1', 'badge')
        assert p.js('document.querySelector("#extensions .ext").title', 'chrome') == 'Test it'
        # The pop-up knows the tab it belongs to.
        p.js('document.querySelector("#extensions .ext").click();1', 'chrome')
        p.until(lambda: p.ask('popup-eval ' + extension['id'] + ' document.body.dataset.url') == base + '/ext?2', 'pop-up')
        # Its keyboard shortcut, and listeners that Chrome allows but WebKit does not.
        ask = lambda: p.ask('popup-eval ' + extension['id'] + ' (chrome.runtime.sendMessage({ask:"marks"}).then(r=>document.body.dataset.marks=JSON.stringify(r)),document.body.dataset.marks)')
        p.until(lambda: json.loads(ask() or '{}').get('late'), 'late listeners')
        before = json.loads(ask())['marks']
        p.ask('ext-key y')
        p.until(lambda: json.loads(ask())['marks'] == before + 1, 'shortcut')
        # A newer version comes by itself, unless it wants more.
        listed = lambda: json.loads(pathlib.Path(home, 'Library/Application Support/patina/extensions/extensions.json').read_text())[0]
        manifest = json.loads(EXTENSION['manifest.json'])
        (source / 'manifest.json').write_text(json.dumps({**manifest, 'version': '1.1', 'permissions': manifest['permissions'] + ['cookies']}))
        p.ask('ext-update ' + str(source))
        assert listed()['version'] == '1.0' and listed()['waiting'], listed()
        (source / 'manifest.json').write_text(json.dumps({**manifest, 'version': '1.2'}))
        p.ask('ext-update ' + str(source))
        assert listed()['version'] == '1.2' and not listed()['waiting'], listed()
        p.until(lambda: p.ask('extensions')[0]['ready'] and not p.ask('extensions')[0]['problem'], 'new version')
        assert not [f for f in (source.parent / 'Library/Application Support/patina/extensions').iterdir() if f.name.startswith('.new')]
        # Private tabs are left alone.
        p.action('private')
        Patina.go(p, base + '/ext?private', 'Ext')
        assert p.js('document.documentElement.dataset.ext') is None and p.js('document.querySelectorAll("#extensions .ext").length', 'chrome') == 0
        p.action('close_tab')
        # Its own page, and back to a website in the same tab.
        p.ask('ext-command webext-options ' + extension['id'])
        p.until(lambda: p.active()['title'] == 'Options true', 'options page')
        Patina.go(p, base + '/b?after', 'Page B')
        p.js("window.open('webkit-extension://%s/options.html');1" % extension['id'])
        # It is there from the first page on after a restart, and remembers what it saved.
        Patina.go(p, base + '/ext?3', 'Ext')
        p.until(answer, 'second answer')
        p.quit()
        p = profile_app(home, base + '/ext?4')
        p.until(lambda: p.ask('profiles')['browser'] and p.state()['tabs'] and p.active()['title'] == 'Ext' and answer(), 'after the restart', 15)
        assert answer()['n'] >= 3, answer()
        p.ask('ext-command webext-toggle ' + extension['id'])
        p.until(lambda: not p.ask('extensions')[0]['enabled'], 'off')
        Patina.go(p, base + '/ext?5', 'Ext')
        assert p.js('document.documentElement.dataset.ext') is None
        p.ask('ext-command webext-remove ' + extension['id'])
        p.until(lambda: p.ask('extensions') == [], 'removed')
        # User scripts follow their header.
        folder = pathlib.Path(home, 'Library/Application Support/patina/extensions')
        (folder / 'late.js').write_text('// ==UserScript==\n// @name late\n// @match http://127.0.0.1/ext*\n// ==/UserScript==\ndocument.documentElement.dataset.late=1')
        (folder / 'early.js').write_text('// ==UserScript==\n// @name early\n// @match http://127.0.0.1/ext*\n// @run-at document-start\n// @grant GM_addStyle\n// ==/UserScript==\ndocument.documentElement.dataset.early=document.readyState+typeof GM_addStyle')
        p.quit()
        p = profile_app(home, base + '/ext?6')
        p.until(lambda: p.ask('profiles')['browser'] and p.state()['tabs'] and p.active()['title'] == 'Ext' and p.js('document.documentElement.dataset.late') == '1', 'user script')
        assert p.js('document.documentElement.dataset.early') == 'loadingfunction'
        Patina.go(p, base + '/b?none', 'Page B')
        assert p.js('document.documentElement.dataset.late') is None and p.js('document.documentElement.dataset.early') is None
    finally:
        if p.process.poll() is None:
            p.quit()


# These start Patina themselves.
ALONE = [extensions_run, restore_after_crash, profiles_are_separate, the_profile_window_opens_first]


def main():
    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f'http://127.0.0.1:{server.server_port}'
    home = tempfile.mkdtemp(prefix='patina-e2e-')
    failed, started, p = 0, time.time(), fresh(home)
    if os.environ.get('PATINA_DRIVER_LOG'):
        p.until(lambda: p.js('typeof patina', 'chrome') == 'object', 'toolbar')
        p.js("addEventListener('click',e=>ipc.postMessage('dbg|'+[e.isTrusted,e.screenX,e.screenY,e.target.id,e.detail]),true);1", 'chrome')
    for check in TESTS + ALONE:
        if ONLY and not any(name in check.__name__ for name in ONLY.split(',')):
            continue
        begin = time.time()
        try:
            if check in ALONE:
                if p.process.poll() is None:
                    p.quit()
                check(home, base)
            else:
                if p.process.poll() is not None:
                    p = Patina(home)
                check(p, base)
            print(f'ok    {check.__name__} ({time.time() - begin:.1f}s)', flush=True)
        except Exception as error:
            failed += 1
            print(f'FAIL  {check.__name__}: {type(error).__name__}: {str(error)[:900]}', flush=True)
            lines = [frame.lineno for frame in traceback.extract_tb(error.__traceback__) if frame.filename == __file__]
            print(f'      lines {lines}', flush=True)
    if p.process.poll() is None:
        p.process.terminate()
    log = pathlib.Path(home, 'stderr.log').read_text().strip()
    if log:
        print('--- stderr\n' + log[-3000:])
    shutil.rmtree(home, ignore_errors=True)
    print(f'{failed} failed, {time.time() - started:.0f}s')
    sys.exit(bool(failed))


if __name__ == '__main__':
    main()
