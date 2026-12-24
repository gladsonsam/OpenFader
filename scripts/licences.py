#!/usr/bin/env python3
"""List the licences of everything that is linked into the programs.

  python3 scripts/licences.py          write app/assets/licences/licences.txt
  python3 scripts/licences.py --check  fail when that file is out of date

Run it after a change of Cargo.lock. Both fail on a licence that does not go
with GPL-3.0-or-later, and on a crate whose licence cannot be told.
"""
import json
import os
import re
import shutil
import subprocess
import sys
from collections import deque
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / 'app/assets/licences/licences.txt'
RULE = '-' * 80

# Goes with GPL-3.0-or-later. Add to it only after reading the licence.
ALLOWED = {
    '0BSD', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', 'BSL-1.0', 'CC0-1.0',
    'GPL-3.0-or-later', 'ISC', 'LGPL-2.1-or-later', 'LGPL-3.0-or-later', 'MIT',
    'MPL-2.0', 'Unicode-3.0', 'Unicode-DFS-2016', 'Unlicense', 'Zlib',
}
EXCEPTIONS = {'LLVM-exception'}

# Crates that name a file instead of a licence, and what is in that file.
READ = {'allo-isolate': ('Apache-2.0', 'Apache License')}

LICENCE_FILE = re.compile(r'(un)?licen[cs]e|copying|copyright|notice', re.I)
NOT_TEXT = {'.rs', '.toml', '.html', '.json', '.yml', '.yaml', '.py', '.sh'}

MIT = """MIT License

Copyright (c) {authors}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

ASIO = """Only in the program for Windows.

ASIO is a trademark and software of Steinberg Media Technologies GmbH.
(c) Steinberg Media Technologies GmbH, All Rights Reserved.

The software development kit is offered under the Steinberg ASIO License or
version 3 of the GNU General Public License. OpenFader uses it under version 3
of the GNU General Public License, which is in this list under OpenFader."""


def choose(expression):
    """The licences to follow for an SPDX expression. ValueError if none fits."""
    words = deque(re.findall(r'[()]|[^\s()]+', expression.replace('/', ' OR ')))

    def either():
        options = [both()]
        while words and words[0] == 'OR':
            words.popleft()
            options.append(both())
        fits = [option for option in options if option is not None]
        # The Apache text needs no name in it, so it can stand in for a missing file.
        return min(fits, key=lambda o: (len(o), o != ['Apache-2.0'], o != ['MIT']), default=None)

    def both():
        parts = [single()]
        while words and words[0] == 'AND':
            words.popleft()
            parts.append(single())
        return None if None in parts else sorted({name for part in parts for name in part})

    def single():
        if not words:
            raise ValueError('cannot be read')
        word = words.popleft()
        if word == '(':
            inside = either()
            if not words or words.popleft() != ')':
                raise ValueError('cannot be read')
            return inside
        fits = word in ALLOWED
        if words and words[0] == 'WITH':
            words.popleft()
            fits = bool(words) and words.popleft() in EXCEPTIONS and fits
        return [word] if fits else None

    chosen = either()
    if words:
        raise ValueError('cannot be read')
    if chosen is None:
        raise ValueError('does not go with GPL-3.0-or-later')
    return chosen


def shipped():
    """Every crate from elsewhere that is linked on any system."""
    cargo = shutil.which('cargo') or str(Path.home() / '.cargo/bin/cargo')
    command = [cargo, 'metadata', '--locked', '--format-version', '1']
    data = json.loads(subprocess.run(
        command, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    packages = {package['id']: package for package in data['packages']}
    nodes = {node['id']: node for node in data['resolve']['nodes']}
    todo, seen = list(data['workspace_members']), set()
    while todo:
        identity = todo.pop()
        if identity in seen:
            continue
        seen.add(identity)
        # Tools for the build and the tests are not in the programs.
        todo += [dep['pkg'] for dep in nodes[identity]['deps']
                 if any(kind['kind'] is None for kind in dep['dep_kinds'])]
    found = [packages[identity] for identity in seen - set(data['workspace_members'])]
    return sorted(found, key=lambda package: (package['name'], package['version']))


def clean(text):
    text = text.replace('\ufeff', '').replace('\xa0', ' ').expandtabs(4)
    lines = [line.rstrip() for line in text.splitlines()]
    # A line of dashes separates the parts of the list.
    return '\n'.join('' if line == RULE else line for line in lines).strip('\n')


def texts(package):
    folder = Path(package['manifest_path']).parent
    paths = {folder / package['license_file']} if package['license_file'] else set()
    for place, _, names in os.walk(folder):
        paths |= {Path(place, name) for name in names
                  if LICENCE_FILE.match(name) and Path(name).suffix.lower() not in NOT_TEXT}
    paths = sorted(paths, key=lambda path: path.relative_to(folder).as_posix())
    found = [clean(path.read_text(encoding='utf-8', errors='replace')) for path in paths]
    return [text for text in found if text]


def hidden_notice(package):
    """An MPL-2.0 file can say that it must not be combined with the GPL."""
    # With the end of the sentence, as the licence text itself has the words too.
    notice = re.compile(r'Form\s+is\s+.?Incompatible\s+With\s+Secondary', re.I)
    folder = Path(package['manifest_path']).parent
    return any(notice.search(re.sub(r'\s*(//+!?|\*)\s*', ' ', path.read_text(
        encoding='utf-8', errors='replace'))) for path in folder.rglob('*.rs'))


def build():
    entries, problems, missing = {}, [], []
    apache = None

    def add(name, text):
        # The same text with other line breaks is the same licence.
        key = ' '.join(text.split())
        names = entries.setdefault(key, ([], text))[0]
        if name not in names:
            names.append(name)

    for package in shipped():
        name = f"{package['name']} {package['version']}"
        found = texts(package)
        licence = package['license']
        if licence is None and package['name'] in READ:
            named, words = READ[package['name']]
            if any(words in text for text in found):
                licence = named
        if licence is None:
            problems.append(f'{name}: names no licence')
            continue
        try:
            chosen = choose(licence)
        except ValueError as error:
            problems.append(f'{name}: {licence}: {error}')
            continue
        if 'MPL-2.0' in chosen and hidden_notice(package):
            problems.append(f'{name}: {licence}: has files that exclude the GPL')
            continue
        label = f'{name} ({licence})'
        for text in found:
            if text.lstrip().startswith('Apache License') and 'END OF TERMS' in text:
                apache = apache or text
            add(label, text)
        if not found:
            missing.append((label, chosen, package['authors']))

    if apache is None:
        problems.append('no crate holds the text of Apache-2.0')
    for label, chosen, authors in missing:
        for licence in chosen:
            if licence == 'Apache-2.0' and apache:
                add(label, apache)
            elif licence == 'MIT':
                names = [re.sub(r'\s*<[^>]*>', '', author) for author in authors]
                add(label, MIT.format(authors=', '.join(names) or f'the authors of {label}'))
            elif licence != 'Apache-2.0':
                problems.append(f'{label}: has no licence file')
    if problems:
        sys.exit('Licences that need a look:\n  ' + '\n  '.join(problems))

    own = [
        (['OpenFader (GPL-3.0-or-later)'], clean((ROOT / 'LICENSE').read_text(encoding='utf-8'))),
        (['Barlow (OFL-1.1)'],
         clean((ROOT / 'app/assets/fonts/OFL.txt').read_text(encoding='utf-8'))),
        (['ASIO SDK (GPL-3.0)'], ASIO),
    ]
    add('Rust standard library (MIT OR Apache-2.0)', apache)
    parts = own + sorted(entries.values(), key=lambda entry: entry[0])
    body = f'\n{RULE}\n'.join('\n'.join(names) + '\n\n' + text for names, text in parts)
    return body + '\n', missing


def main():
    if sys.argv[1:] not in ([], ['--check']):
        sys.exit(__doc__)
    text, missing = build()
    if sys.argv[1:]:
        if not OUTPUT.is_file() or OUTPUT.read_text(encoding='utf-8') != text:
            sys.exit(f'{OUTPUT.relative_to(ROOT)} is out of date: '
                     'run python3 scripts/licences.py and commit it.')
        print('Licences are up to date.')
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(text, encoding='utf-8', newline='\n')
    print(f'Wrote {OUTPUT.relative_to(ROOT)}.')
    if missing:
        print('Without a licence file, listed with the standard text:')
        print('\n'.join(f'  {label}' for label, _, _ in missing))


if __name__ == '__main__':
    main()
