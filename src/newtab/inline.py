#!/usr/bin/env python3
"""Bundle the split New Tab source and local assets into Wry's single HTML page."""
import base64
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MIME = {'.woff2': 'font/woff2', '.png': 'image/png', '.svg': 'image/svg+xml'}

MARKER = 'window.HOME_SETTINGS={};window.ICON_OPTIONS=[];'


def data_uri(path):
    path = path.resolve()
    if not path.is_relative_to(ROOT):
        raise ValueError(f'Asset escapes New Tab source directory: {path}')
    mime = MIME.get(path.suffix.lower())
    if not mime:
        raise ValueError(f'Unsupported embedded asset type: {path.suffix}')
    return f'data:{mime};base64,' + base64.b64encode(path.read_bytes()).decode('ascii')


def inline_css(css, css_path):
    pattern = re.compile(r'url\((["\']?)((?:\.\./)?assets/[^)"\']+)\1\)')
    return pattern.sub(lambda m: 'url("' + data_uri(css_path.parent / m.group(2)) + '")', css)


def inline_text(match):
    """Embed a file as inert text that the page reads on demand (see lazyText in 01-settings.js)."""
    path = ROOT / match.group(2)
    if path.suffix == '.png':
        text = data_uri(path)
    else:
        text = path.read_text(encoding='utf-8')
        if path.suffix == '.css':
            text = inline_css(text, path)
    if '</script' in text.lower() or '<!--' in text:
        raise ValueError(f'{path.name} would end or confuse its script element')
    return match.group(1) + '>' + text + '</script>'


def build():
    html = (ROOT / 'index.html').read_text(encoding='utf-8')
    html = re.sub(
        r'<link rel="stylesheet" href="([^"]+)">',
        lambda m: '<style>\n' + inline_css((ROOT / m.group(1)).read_text(encoding='utf-8'), ROOT / m.group(1)) + '\n</style>',
        html,
    )
    html = re.sub(
        r'<script src="([^"]+)"></script>',
        lambda m: '<script>\n' + (ROOT / m.group(1)).read_text(encoding='utf-8') + '\n</script>',
        html,
    )
    html = re.sub(r'(<script type="text/plain" id="[^"]+") data-src="([^"]+)"></script>', inline_text, html)
    if html.count(MARKER) != 1:
        raise ValueError('The settings marker must appear exactly once')
    output = ROOT / 'newtab.single.html'
    output.write_text(html, encoding='utf-8')
    print(f'wrote {output.name} ({len(html) // 1024} KB)')


if __name__ == '__main__':
    build()
