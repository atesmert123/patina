#!/usr/bin/env python3
"""Renew the filter lists in assets/ from EasyList, EasyPrivacy and uBlock Origin.

Usage: scripts/update-filters.py [folder with already downloaded lists]
Writes ublock-origin/host-rules.txt (hosts), filters/network.txt (addresses and exceptions) and
filters/cosmetic.txt (what to hide). Keeps only rules that WebKit can apply by itself, so no
script has to run for them; src/filters.rs turns them into WebKit's format. Build Patina afterwards.
"""
import collections, pathlib, re, sys, urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent / 'assets'
UBO = 'https://ublockorigin.github.io/uAssets/filters/'
SOURCES = {
    'easylist': 'https://easylist.to/easylist/easylist.txt',
    'easyprivacy': 'https://easylist.to/easylist/easyprivacy.txt',
    'ublock-filters': UBO + 'filters.min.txt',
    'ublock-privacy': UBO + 'privacy.min.txt',
    'ublock-badware': UBO + 'badware.min.txt',
    'ublock-unbreak': UBO + 'unbreak.min.txt',
}
# uBlock Origin's short names.
SHORT = {'3p': 'third-party', '1p': '~third-party', '~3p': '~third-party', '~1p': 'third-party', 'first-party': '~third-party',
         'xhr': 'xmlhttprequest', 'css': 'stylesheet', 'frame': 'subdocument', 'from': 'domain', 'ghide': 'generichide', 'ehide': 'elemhide'}
TYPES = {'script', 'image', 'stylesheet', 'xmlhttprequest', 'subdocument', 'media', 'font', 'ping', 'websocket', 'other', 'object'}
HOST = re.compile(r'(?=.*\.)[a-z0-9_][a-z0-9._-]*[a-z0-9]')
# Needs a script (:has-text, +js), or is not a selector at all.
NOT_CSS = re.compile(r':-abp-|:has-text|:contains\(|:upward|:xpath|:matches-|:min-text|:others|:watch-attr|:remove|:style|:if\(|:if-not|:nth-ancestor|:shadow|^\+js|^\^|\{|\\$|:has\(.*:has\(')



def is_quick(selector):
    """Can WebKit look this up by a class or id? Others are compared with every element of every
    page: 800 of them made large pages 30 ms slower, while 13,000 quick ones cost next to nothing."""
    plain = re.sub(r'\[[^\]]*\]|\([^)]*\)', '', selector)
    return ':' not in plain and all(re.search(r'[.#][\w-]', re.split(r'[\s>+~]+', part.strip())[-1]) for part in plain.split(','))


def options_of(text):
    """The options WebKit can express, or None if the rule needs more than that."""
    kept = []
    for option in filter(None, text.split(',')):
        name, _, value = option.partition('=')
        name = SHORT.get(name, name)
        if name.startswith('~') and name[1:] in SHORT:
            name = '~' + SHORT[name[1:]]
        if name == 'domain':
            names = value.split('|')
            good = [n for n in names if HOST.fullmatch(n.lstrip('~'))]
            if not good or len({n[0] == '~' for n in good}) > 1 or any(n[0] == '~' for n in names) and good != names:
                return None
            kept.append('domain=' + '|'.join(good))
        elif name.lstrip('~') in TYPES | {'third-party'}:
            kept.append(name)
        elif name in ('generichide', 'elemhide'):
            kept.append(name)
        elif name != 'important':
            return None
    return kept


def main():
    hosts, blocks, allows, hidden, shown, generic_off = set(), set(), set(), collections.defaultdict(set), collections.defaultdict(set), set()
    for name, address in SOURCES.items():
        if len(sys.argv) > 1:
            text = pathlib.Path(sys.argv[1], name + '.txt').read_text()
        else:
            text = urllib.request.urlopen(address, timeout=60).read().decode()
        assert len(text) > 1000 and '||' in text, f'{name} looks wrong'
        for line in text.splitlines():
            line = line.strip()
            if not line or line[0] in '![' or not line.isascii() or line.startswith('# '):
                continue
            match = re.match(r'([^\s#]*?)(#@?#)(.+)$', line)
            if match and '/' not in match[1]:
                where, kind, selector = match.groups()
                names = where.split(',') if where else []
                good = [n for n in names if HOST.fullmatch(n.lstrip('~'))]
                if NOT_CSS.search(selector) or bool(names) != bool(good):
                    continue
                if any(n[0] == '~' for n in names):
                    # "Everywhere but there" is a general rule with exceptions; a mix is rare.
                    if kind == '##' and good == names and all(n[0] == '~' for n in names):
                        hidden[selector].add('')
                        shown[selector] |= {n[1:] for n in names}
                    continue
                (hidden if kind == '##' else shown)[selector] |= set(good or [''])
                continue
            if '##' in line or '#$#' in line or '#?#' in line or '#@#' in line:
                continue
            allow, rule = line.startswith('@@'), line.removeprefix('@@')
            if rule.startswith('/') and re.search(r'/(\$[^/]*)?$', rule) and re.search(r'[\\^$()\[\]|+]', rule[1:].rsplit('/', 1)[0]):
                continue  # a regular expression
            pattern, _, tail = rule.partition('$') if re.search(r'\$[~a-z0-9]', rule) else (rule, '', '')
            options = options_of(tail)
            if options is None or ' ' in rule or '|' in pattern.removeprefix('||').strip('|'):
                continue
            bare = re.fullmatch(r'\|\|([a-z0-9._-]+)\^', pattern)
            if 'generichide' in options or 'elemhide' in options:
                if allow and bare and HOST.fullmatch(bare[1]):
                    generic_off.add(bare[1])
                continue
            if len(pattern.strip('*|^')) < 4 and not any(o.startswith('domain=') and '~' not in o for o in options):
                continue  # would match nearly everything
            if bare and not allow and HOST.fullmatch(bare[1]) and set(options) <= {'third-party'}:
                hosts.add(bare[1])
            else:
                (allows if allow else blocks).add(pattern + ('$' + ','.join(sorted(options)) if options else ''))

    hosts -= {re.match(r'\|\|([^^/$*]+)', rule)[1] for rule in allows if re.fullmatch(r'\|\|[^^/$*]+\^', rule)}

    def listed(host):
        while '.' in host:
            if host in hosts:
                return True
            host = host.partition('.')[2]
        return False

    hosts = {host for host in hosts if not listed(host.partition('.')[2])}
    # Third-party requests to these hosts are blocked already.
    blocks = {rule for rule in blocks if not ((m := re.match(r'\|\|([a-z0-9._-]+)[\^/:]', rule)) and listed(m[1]))}
    network = sorted(blocks) + ['@@' + rule for rule in sorted(allows)]

    cosmetic = ['@@||%s^$generichide' % host for host in sorted(generic_off)]
    by_place = collections.defaultdict(list)
    for selector, places in sorted(hidden.items()):
        off = shown.get(selector, set())
        if '' in off:
            continue
        if '' in places:
            if is_quick(selector):
                by_place[','.join('~' + host for host in sorted(off))].append(selector)
        elif places - off:
            by_place[','.join(sorted(places - off))].append(selector)
    cosmetic += [f'{place}##{selector}' for place, selectors in sorted(by_place.items()) for selector in selectors]

    (ROOT / 'ublock-origin/host-rules.txt').write_text('\n'.join(sorted(hosts)) + '\n')
    (ROOT / 'filters').mkdir(exist_ok=True)
    (ROOT / 'filters/network.txt').write_text('\n'.join(network) + '\n')
    (ROOT / 'filters/cosmetic.txt').write_text('\n'.join(cosmetic) + '\n')
    general = sum(line.startswith(('##', '~')) for line in cosmetic)
    print(f'{len(hosts)} hosts, {len(blocks)} addresses, {len(allows)} exceptions, {len(cosmetic)} hiding rules ({general} for every site)')


if __name__ == '__main__':
    main()
