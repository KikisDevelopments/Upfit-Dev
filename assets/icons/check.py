"""Upfit icon lint + offline sheet. Standard library, Python 3.10+."""
import argparse
from collections import Counter
from html import escape
import json
from pathlib import Path
import re
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parent
NS = '{http://www.w3.org/2000/svg}'
PILOT = """tool.select tool.move tool.rotate tool.scale
level.vertex level.edge level.polygon level.element
level.object mesh.extrude mesh.weld mesh.fill
mesh.break mesh.connect mesh.detach mesh.attach
mesh.mirror create.poly_single panel.uv view.frame_all
view.frame_sel view.quad panel.sirens panel.preflight""".split()
CSS = """*{box-sizing:border-box}
body{margin:0;background:#101113;color:#d4d6db;font:14px 'Segoe UI',sans-serif}
header,section{max-width:1504px;margin:auto;padding:14px 16px}
header,aside{display:flex;align-items:center;gap:12px;flex-wrap:wrap}
header svg{width:86px;height:86px}
aside svg{width:24px;height:24px;color:#4c8dff}
h1,h2,p{margin:0}
h1{font-size:25px}
p{margin-top:6px;color:#b8bfc9}
h2{font-size:15px;padding:0 0 10px;color:#a7c9ff}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,355px),1fr));gap:5px}
article{background:#1e2023;border-radius:6px;overflow:hidden}
b{display:flex;justify-content:space-between;font:12px Consolas,monospace;padding:6px 9px}
small{color:#9cb5da}
article div{display:flex}
span{width:50%;display:flex;justify-content:space-evenly;align-items:center;height:58px;background:#161719}
span+span{color:#24272c;background:#f1f2f4}
span svg:nth-child(1){width:16px}
span svg:nth-child(2){width:20px}
span svg:nth-child(3){width:24px}
span svg:nth-child(4){width:48px}
section{break-inside:avoid}
section+section{border-top:1px solid #2a2c31}"""


def glyph(source, alternate):
    root = ET.fromstring(source)
    assert root.tag == NS + 'svg' and root.attrib == {
        'viewBox': '0 0 24 24', 'stroke': 'currentColor', 'fill': 'none',
        'stroke-width': '2.5' if alternate else '2',
        'stroke-linecap': 'round', 'stroke-linejoin': 'round',
    }, 'wrong SVG root or paint'
    assert len(root) and not (root.text or '').strip()
    assert '<!' not in source and '<?' not in source and source.count('xmlns') == 1
    accents = 0
    for child in root:
        assert not len(child) and not (child.text or '').strip() and not (child.tail or '').strip()
        attrs = dict(child.attrib)
        fill = attrs.pop('fill', 'none')
        assert fill in {'none', 'currentColor'}
        accents += fill == 'currentColor'
        if child.tag == NS + 'path':
            assert attrs.keys() == {'d'} and re.fullmatch(r'M[MLHVCSQTAZ0-9., -]+', attrs['d'])
        else:
            assert child.tag == NS + 'circle' and attrs.keys() == {'cx', 'cy', 'r'}
            assert float(attrs['r']) > 0
        for value in attrs.values():
            assert all((float(n) * 2).is_integer() for n in re.findall(r'-?[0-9.]+', value)), value
    assert accents <= 1


def inspect(rows):
    expected, owners = set(), {}
    for key, row in rows.items():
        file = row['file']
        assert row['title'] and row['category'] and row['where'] and row['priority'] in {'P1','P2','P3'}, key
        if file is None:
            assert row['status'] in {'Text menu', 'Live swatch + key', 'Keyboard only'} and not row['shared-with'], key
            continue
        family = {k for k, v in rows.items() if v['file'] == file}
        assert set(row['shared-with']) == family - {key}, key
        if row['status'] == 'drawn':
            assert re.fullmatch(r'[a-z0-9_]+[.]svg', file) and file == key.replace('.', '_') + '.svg', key
            assert file not in owners, key
            owners[file] = key
            expected.add(file)
            if 'alternative' in row:
                assert key in PILOT and row['alternative'] == '_alt/' + file, key
                expected.add(row['alternative'])
        else:
            assert row['status'] == 'shared', key
    for row in rows.values():
        if row['file']:
            assert row.get('alternative') == rows[owners[row['file']]].get('alternative')
    actual = {p.relative_to(ROOT).as_posix() for p in ROOT.rglob('*.svg')}
    assert actual == expected, actual ^ expected
    images, seen = {}, set()
    for file in sorted(expected):
        data = (ROOT / file).read_bytes()
        assert len(data) < 1500, file
        source = data.decode('utf8').strip()
        try:
            glyph(source, file.startswith('_alt/'))
        except Exception as error:
            raise ValueError(file) from error
        content = ET.canonicalize(source, strip_text=True)
        assert content not in seen, file
        seen.add(content)
        images[file] = source
    print(len(rows), 'rows;', len(expected), 'SVGs;', len(owners), 'originals;',
          Counter(rows[i]['priority'] for i in owners.values()),
          'max bytes:', max((ROOT / n).stat().st_size for n in expected))
    return images


def sheet(rows, images):
    def order(i):
        row = rows[i]
        return row['priority'], row['category'], i

    paired = sorted((i for i in PILOT if 'alternative' in rows[i]), key=order)
    first = [(i, kind) for i in paired for kind in ('file', 'alternative')]
    first += [(i, 'file') for i in sorted(set(PILOT) - set(paired), key=order)]
    rest = [(i, 'file') for i in sorted(rows, key=order) if rows[i]['status'] == 'drawn' and i not in PILOT]
    pages = [first] + [rest[j:j+32] for j in range(0, len(rest), 32)]
    brand = ''.join((ROOT.parent / 'brand' / f'upfit-{app}-icon.svg').read_text(encoding='utf8').strip()
                    for app in ('studio', 'sirens'))
    strip = ''.join(images[rows[i]['file']] for i in paired)
    out = [f'''<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Upfit · Signal / 24</title><style>{CSS}</style></head><body>
<header>{brand}<footer><h1>Upfit &nbsp; / &nbsp; Signal 24</h1>
<p>Studio + Sirens &nbsp; · &nbsp; 2 stroke recommended &nbsp; / &nbsp; 2.5 comparison &nbsp; · &nbsp; 16, 20, 24, 48 px on each theme</p></footer>
<aside>{strip}</aside></header><main>''']
    for index, page in enumerate(pages, 1):
        title = 'Pilot · quick tools, levels, views and docks' if index == 1 else ' / '.join(
            dict.fromkeys(rows[i]['category'] for i, _ in page))
        out.append(f'<section><h2>{index:02} &nbsp; {escape(title)}</h2><div class="grid">')
        for key, kind in page:
            row = rows[key]
            file = row[kind]
            strip = '<span>' + images[file] * 4 + '</span>'
            out.append(f'<article title="{escape(row["title"])}"><b>{file}<small>{escape(row["category"])} · '
                       f'{row["priority"]}</small></b><div>{strip}{strip}</div></article>')
        out.append('</div></section>')
    out.append('</main></body></html>')
    return '\n'.join(out) + '\n'


if __name__ == '__main__':
    if not __debug__:
        raise SystemExit('Run without -O to enable checks.')
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--refresh', action='store_true', help='regenerate index.html after validating SVGs')
    args = cli.parse_args()
    manifest = json.loads((ROOT / 'manifest.json').read_text(encoding='utf8'))
    result = sheet(manifest, inspect(manifest))
    target = ROOT / 'index.html'
    if args.refresh:
        target.write_text(result, encoding='utf8', newline='\n')
    assert target.read_text(encoding='utf8') == result, 'stale sheet: run with --refresh'
    print('PASS: SVG rules, inventory, duplicates, offline sheet')
