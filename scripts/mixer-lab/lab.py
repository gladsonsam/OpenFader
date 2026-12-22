#!/usr/bin/env python3
"""Manual emulator verification; deliberately separate from repository test gates."""
import argparse
import contextlib
import datetime as dt
import fcntl
import hashlib
import functools
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import time
import urllib.request

sys.dont_write_bytecode = True
from probes import SCENARIOS, stages
import virtual_audio

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
MATRIX = json.loads((HERE / 'matrix.json').read_text())
CACHE = Path(os.environ.get('OPENFADER_LAB_HOME', Path.home() / '.cache/openfader-mixer-lab')).resolve()
SOURCE = CACHE / 'sidecar' / MATRIX['sidecar_commit']
XAIRSIM = CACHE / 'xairsim' / MATRIX['xairsim_commit']
ADAPTER = CACHE / 'adapter' / MATRIX['sidecar_commit']
TARGET = CACHE / 'target'


def call(args, **kwargs):
    print('+', ' '.join(map(str, args)), flush=True)
    return subprocess.run(list(map(str, args)), check=kwargs.pop('check', True), **kwargs)


def dart():
    candidates = [os.environ.get('DART'), shutil.which('dart'),
                  str(Path.home() / 'flutter-3.47/bin/dart'),
                  str(Path.home() / 'sdks/flutter/bin/dart')]
    for value in candidates:
        if value and Path(value).is_file():
            return value
    raise RuntimeError('Dart unavailable: set DART to the Flutter SDK bin/dart')


def checkout(directory, repository, commit):
    directory.mkdir(parents=True, exist_ok=True)
    if not (directory / '.git').exists():
        call(['git', 'init', directory])
        call(['git', '-C', directory, 'remote', 'add', 'origin', repository])
        call(['git', '-C', directory, 'fetch', '--depth=1', 'origin', commit])
        call(['git', '-C', directory, 'checkout', '--detach', 'FETCH_HEAD'])
    verify_source(directory, commit)


def setup(source=None):
    if source in (None, 'xairsim'):
        import yaml  # noqa: F401  The simulator needs PyYAML and Python 3.11.
        checkout(XAIRSIM, MATRIX['xairsim_repository'], MATRIX['xairsim_commit'])
    if source in (None, 'sidecar'):
        setup_sidecar()
    build_host()
    print('Lab ready. Run: python3 scripts/mixer-lab/lab.py run')


def setup_sidecar():
    checkout(SOURCE, MATRIX['sidecar_repository'], MATRIX['sidecar_commit'])
    ADAPTER.mkdir(parents=True, exist_ok=True)
    dependencies = '\n'.join(
        f'{name} = {{ path = {json.dumps(str(SOURCE / "rust/crates" / name))} }}'
        for name in ['livedaw-engine', 'livedaw-wing', 'livedaw-x32',
                     'livedaw-session', 'livedaw-ahmidi'])
    (ADAPTER / 'Cargo.toml').write_text(
        '[package]\nname = "openfader-sidecar-lab"\nversion = "0.1.0"\nedition = "2021"\n'
        'publish = false\n[workspace]\n[[bin]]\nname = "openfader-sidecar-lab"\npath = "main.rs"\n'
        '[dependencies]\n' + dependencies + '\n')
    shutil.copyfile(HERE / 'sidecar-host.rs', ADAPTER / 'main.rs')
    # Seed dependency versions from upstream. Cargo adds this small host package.
    if not (ADAPTER / 'Cargo.lock').exists():
        shutil.copyfile(SOURCE / 'rust/Cargo.lock', ADAPTER / 'Cargo.lock')
        call(['cargo', 'build', '--manifest-path', ADAPTER / 'Cargo.toml',
              '--target-dir', TARGET, '-j', '2'])
    else:
        call(['cargo', 'build', '--locked', '--manifest-path', ADAPTER / 'Cargo.toml',
              '--target-dir', TARGET, '-j', '2'])


def verify_source(directory, commit):
    sha = subprocess.check_output(['git', '-C', str(directory), 'rev-parse', 'HEAD'], text=True).strip()
    dirty = subprocess.check_output(['git', '-C', str(directory), 'status', '--porcelain'], text=True).strip()
    if sha != commit or dirty:
        raise RuntimeError(f'{directory} must match its clean pinned commit; never patch the emulator to pass')


@functools.lru_cache(maxsize=1)
def cargo_host():
    # Cargo configuration can redirect output even without CARGO_TARGET_DIR.
    metadata = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--locked', '--no-deps', '--format-version', '1'],
        cwd=ROOT, text=True))
    return Path(metadata['target_directory']) / 'debug/openfader-serve'


def host_binary():
    # Each checkout keeps its own copy, so checkouts can share a target directory.
    return CACHE / 'hosts' / hashlib.sha256(str(ROOT).encode()).hexdigest()[:16] / 'openfader-serve'


def build_host(**kwargs):
    # The lock also covers the copy. Another checkout must not replace the
    # binary between this build and its copy.
    CACHE.mkdir(parents=True, exist_ok=True)
    with (CACHE / 'build.lock').open('w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        call(['cargo', 'build', '--locked', '-p', 'openfader-serve', '-p', 'openfader-audio', '--bins'],
             cwd=ROOT, **kwargs)
        # The host starts the audio helper beside its own executable.
        for name in ('openfader-serve', 'openfader-capture-helper'):
            target = host_binary().with_name(name)
            target.parent.mkdir(parents=True, exist_ok=True)
            staged = target.with_name(f'{name}.{os.getpid()}')
            shutil.copy2(cargo_host().with_name(name), staged)
            staged.replace(target)


def fingerprint(path):
    digest = hashlib.sha256()
    with path.open('rb') as source:
        for block in iter(lambda: source.read(1024 * 1024), b''):
            digest.update(block)
    return {'path': str(path), 'sha256': digest.hexdigest()}


def simulated(model):
    return MATRIX['fixtures'][model].get('source') == 'xairsim'


def preflight(models):
    if not host_binary().is_file():
        raise RuntimeError(f'Missing {host_binary()}; run setup')
    if any(simulated(m) for m in models):
        if not XAIRSIM.is_dir():
            raise RuntimeError('X Air simulator is not installed; run setup xairsim')
        verify_source(XAIRSIM, MATRIX['xairsim_commit'])
    if any(not simulated(m) for m in models):
        verify_source(SOURCE, MATRIX['sidecar_commit'])
        if (ADAPTER / 'main.rs').read_bytes() != (HERE / 'sidecar-host.rs').read_bytes():
            raise RuntimeError('Lab adapter changed; run setup')
        if not (TARGET / 'debug/openfader-sidecar-lab').is_file():
            raise RuntimeError('Missing Sidecar adapter; run setup')


def emulator_command(model):
    """Return arguments, extra environment and the ready line."""
    if simulated(model):
        # Seeded levels give each meter slot its own value.
        return ([sys.executable, '-P', '-u', '-m', 'xairsim', '--host', '127.0.0.1', '--no-load',
                 '--model', MATRIX['fixtures'][model]['expected_model'],
                 '--meter-random', '--meter-seed', '1', '--meter-jitter', '0', '-vv'],
                {'PYTHONPATH': str(XAIRSIM / 'src'), 'PYTHONDONTWRITEBYTECODE': '1'}, 'listening on udp')
    return [TARGET / 'debug/openfader-sidecar-lab', model], {}, 'READY '


@contextlib.contextmanager
def process(args, log, env=None):
    with log.open('w') as output:
        proc = subprocess.Popen(list(map(str, args)), cwd=ROOT, stdout=output,
                                stderr=subprocess.STDOUT, start_new_session=True,
                                env={**os.environ, **(env or {})})
        try:
            yield proc
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGTERM)
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait()


def wait_ready(proc, condition, label, timeout=45):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f'{label} exited {proc.returncode}; see log')
        if condition():
            return
        time.sleep(.1)
    raise TimeoutError(f'{label} not ready after {timeout}s; see log')


def check_ports(model):
    ports = [('udp', 10023), ('udp', 10024)] if model == 'x32' or simulated(model) else (
        [('tcp', 51325)] + ([('tcp', 51328)] if model == 'dlive' else [])
        if model in ('sq5', 'dlive') else [('udp', 2222), ('udp', 2223), ('tcp', 2222)])
    for kind, port in ports:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM if kind == 'udp' else socket.SOCK_STREAM) as s:
            # Match Rust listeners' reuse of closed TCP sockets (TIME_WAIT).
            if kind == 'tcp':
                s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            # Detect wildcard listeners too. Never reuse or kill an unknown process.
            s.bind(('127.0.0.1', port))


def http_ready(port):
    try:
        with urllib.request.urlopen(f'http://127.0.0.1:{port}/healthz', timeout=1) as response:
            return response.status == 200
    except OSError:
        return False


def host_audio(model, directory, scenario):
    """Host settings for the model's USB interface and for client access, where a check uses them."""
    if not simulated(model) or scenario not in (None, 'routing', 'sends') or sys.platform != 'linux':
        return {}
    directory = directory.resolve()
    config = directory / 'asound.conf'
    virtual_audio.write_config(config, f'{MATRIX["fixtures"][model]["expected_model"]} lab interface')
    return {'ALSA_CONFIG_PATH': str(config), 'OPENFADER_DATA_DIR': str(directory / 'recorder'),
            'OPENFADER_RECORDER_TOKEN': secrets.token_hex(32)}


@contextlib.contextmanager
def environment(model, directory, with_host=True, audio=None):
    check_ports(model)
    command, env, ready = emulator_command(model)
    with contextlib.ExitStack() as stack:
        emulog = directory / 'emulator.log'
        emulator = stack.enter_context(process(command, emulog, env))
        wait_ready(emulator, lambda: ready in emulog.read_text(), 'emulator')
        if not with_host:
            yield emulator, None
            return
        # Ask the OS for a free HTTP port; startup must still succeed after release.
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        hostlog = directory / 'host.log'
        host_command = [host_binary(), '--bind', '127.0.0.1', '--port', port]
        if simulated(model):
            # X Air models of one run share a scene library, to recall across models.
            host_command += ['--data-dir', directory.parent / 'library']
        host = stack.enter_context(process(host_command, hostlog, audio))
        wait_ready(host, lambda: http_ready(port), 'OpenFader host')
        yield emulator, port
        if emulator.poll() is not None or host.poll() is not None:
            raise RuntimeError('Lab process exited during verification')


def revision():
    return {
        'commit': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
        'dirty': bool(subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT)),
        'diff_sha256': hashlib.sha256(subprocess.check_output(['git', 'diff', 'HEAD'], cwd=ROOT)).hexdigest(),
        'untracked_sha256': {name: hashlib.sha256((ROOT / name).read_bytes()).hexdigest()
                             for name in subprocess.check_output(
                                 ['git', 'ls-files', '--others', '--exclude-standard', '-z'],
                                 cwd=ROOT, text=True).split('\0') if name},
    }


def tooling_fingerprints():
    return {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(HERE.rglob('*'))
            if p.is_file() and p.suffix in {'.dart', '.rs', '.py', '.json', '.md'}}


def inventory(drivers, output):
    """Export disconnected driver declarations without starting either lab process."""
    recorded = revision()
    source = ROOT / 'crates/engine/examples/provider_inventory.rs'
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    report = {
        'time_utc': dt.datetime.now(dt.timezone.utc).isoformat(),
        'openfader': recorded, 'inventory_sha256': digest,
        'scope': 'Static declarations only. Excludes connected controls, wire, hardware and UI verification.',
        'drivers': {},
    }
    for driver in dict.fromkeys(drivers):
        result = call(['cargo', 'run', '--locked', '--quiet', '-p', 'openfader-engine',
                       '--example', 'provider_inventory', '--', driver], cwd=ROOT, stdout=subprocess.PIPE)
        data = json.loads(result.stdout)
        report['drivers'][driver] = data
        print(f"{driver}: {sum(f['count'] for f in data['topology'])} strips, "
              f"{len(data['params'])} parameter IDs, {len(data['unresolved_ids'])} unresolved IDs, "
              f"{len(data['routing_planes'])} routing planes, {len(data['fx_types'])} driver FX types")
    if recorded != revision() or digest != hashlib.sha256(source.read_bytes()).hexdigest():
        raise RuntimeError('Source changed during inventory. Rerun with stable files.')
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open('x') as stream:
        json.dump(report, stream, indent=2)
        stream.write('\n')
    print(report['scope'])
    print(f'Inventory: {output}')


def isolate():
    """Restart in a loopback-only network, away from real mixers and other runs."""
    if os.environ.get('OPENFADER_LAB_ISOLATED'):
        return
    if not shutil.which('bwrap'):
        print('bwrap not found: using the host network. Run one lab at a time.', flush=True)
        return
    os.environ.update(OPENFADER_LAB_ISOLATED='1', CARGO_NET_OFFLINE='true')
    os.execvp('bwrap', ['bwrap', '--dev-bind', '/', '/', '--unshare-net', '--unshare-pid',
                        '--proc', '/proc', '--die-with-parent', sys.executable, *sys.argv])


def run(models, output, quick=False, scenario=None):
    output.mkdir(parents=True, exist_ok=False)
    report = {'time_utc': dt.datetime.now(dt.timezone.utc).isoformat(),
              'sidecar_commit': MATRIX['sidecar_commit'],
              'xairsim_commit': MATRIX['xairsim_commit'], 'openfader': revision(),
              'scope': 'Emulator protocol evidence only; no UI, hardware, audio, USB or simulator proof',
              'tooling_sha256': tooling_fingerprints(),
              'mode': scenario or ('quick' if quick else 'full'),
              'fixtures': []}
    try:
        with (output / 'build.log').open('w') as build_log:
            build_host(stdout=build_log, stderr=subprocess.STDOUT)
        active = [m for m in models if MATRIX['fixtures'][m]['status'] == 'runnable']
        preflight(active)
        report['executables'] = {'openfader': fingerprint(host_binary()),
                                 'audio_helper': fingerprint(host_binary().with_name('openfader-capture-helper'))}
        if any(not simulated(m) for m in active):
            report['executables']['emulator'] = fingerprint(TARGET / 'debug/openfader-sidecar-lab')
            report['adapter_lock_sha256'] = hashlib.sha256((ADAPTER / 'Cargo.lock').read_bytes()).hexdigest()
        for model in models:
            fixture = MATRIX['fixtures'][model]
            result = {'model': model, 'driver': fixture['driver'], 'status': 'blocked'}
            report['fixtures'].append(result)
            if fixture['status'] != 'runnable':
                result['reason'] = fixture['reason']
                print(f'BLOCKED {model}: {fixture["reason"]}', flush=True)
                continue
            directory = output / model
            directory.mkdir()
            emulator = None
            try:
                audio = host_audio(model, directory, scenario)
                with environment(model, directory, audio=audio) as (emulator, port):
                    result['status'] = 'pass'
                    result['stages'] = []
                    with (directory / 'verification.log').open('w') as log:
                        for name, script, extra, timeout in stages(fixture, quick, scenario):
                            stage = {'name': name, 'status': 'fail'}
                            result['stages'].append(stage)
                            command, env, _ = emulator_command(model)
                            # A probe may start a second emulator, for example to restart it.
                            second = json.dumps({'command': list(map(str, command)), 'env': env})
                            probe = call([dart(), script, '--ws', f'ws://127.0.0.1:{port}/ws',
                                          '--report', directory / f'{name}.json', *extra],
                                         stdout=log, stderr=subprocess.STDOUT, timeout=timeout, check=False,
                                         env={**os.environ, **audio, 'OPENFADER_LAB_EMULATOR': second})
                            stage.update(exit_code=probe.returncode,
                                         status={0: 'pass', 2: 'blocked'}.get(probe.returncode, 'fail'))
                            if probe.returncode == 2:
                                result.update(status='blocked', reason='Explicit coverage gaps; see probe reports')
                            elif probe.returncode != 0:
                                raise subprocess.CalledProcessError(probe.returncode, probe.args)
            except Exception as error:
                result.update(status='fail', reason=str(error))
            if emulator is not None:
                result['fixture_disposed'] = emulator.poll() is not None
                if not result['fixture_disposed']:
                    result.update(status='fail', reason='Owned emulator did not stop')
            result['evidence'] = str(directory)
            print(f'{result["status"].upper()} {model}: {directory}', flush=True)
    except Exception as error:
        report['environment_error'] = str(error)
    finally:
        if revision() != report['openfader'] or tooling_fingerprints() != report['tooling_sha256']:
            report['environment_error'] = 'Source or verification tooling changed during the run; rerun with stable files'
        (output / 'report.json').write_text(json.dumps(report, indent=2) + '\n')
        print(f'Evidence: {output / "report.json"}')
    if 'environment_error' in report or any(r['status'] == 'fail' for r in report['fixtures']):
        return 1
    return 2 if any(r['status'] == 'blocked' for r in report['fixtures']) else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('setup')
    p.add_argument('source', nargs='?', choices=['xairsim', 'sidecar'], help='Install one emulator only')
    sub.add_parser('matrix')
    p = sub.add_parser('inventory', help='Export static engine declarations without connecting to a mixer')
    p.add_argument('drivers', nargs='+', help='Registered driver keys, e.g. xair x32')
    p.add_argument('--output', type=Path, help='New JSON file for the inventory')
    p = sub.add_parser('run')
    p.add_argument('models', nargs='*', choices=list(MATRIX['fixtures']) + ['xair', 'all'],
                   help='Fixtures to run; xair selects every X Air model')
    p.add_argument('--output', type=Path)
    p.add_argument('--quick', action='store_true', help='Run basic checks and X32 extended checks without full sweeps')
    p.add_argument('--scenario', choices=sorted(set(sum(SCENARIOS.values(), ()))), help='Focused provider verification with fresh isolated processes')
    p = sub.add_parser('emulator', help='Foreground emulator for manual app work; Ctrl-C stops it')
    p.add_argument('model', choices=[m for m, f in MATRIX['fixtures'].items() if f['status'] == 'runnable'] + ['sq5', 'dlive'])
    args = parser.parse_args()
    if args.command == 'setup':
        setup(args.source)
    elif args.command == 'matrix':
        print(json.dumps(MATRIX, indent=2))
    elif args.command == 'inventory':
        output = args.output or CACHE / 'inventories' / dt.datetime.now().strftime('%Y%m%d-%H%M%S-%f.json')
        inventory(args.drivers, output.resolve())
    elif args.command == 'emulator':
        preflight([args.model])
        directory = CACHE / 'sessions' / dt.datetime.now().strftime('%Y%m%d-%H%M%S-%f')
        directory.mkdir(parents=True)
        with environment(args.model, directory, with_host=False) as (emulator, _):
            print(f'Emulator {args.model} ready at 127.0.0.1. Logs: {directory}', flush=True)
            emulator.wait()
    else:
        models = args.models or [m for m, f in MATRIX['fixtures'].items() if f['status'] == 'runnable']
        if 'all' in models:
            models = list(MATRIX['fixtures'])
        if 'xair' in models:
            models = [m for m in models if m != 'xair'] + [m for m in MATRIX['fixtures'] if simulated(m)]
        output = (args.output or CACHE / 'runs' / dt.datetime.now().strftime('%Y%m%d-%H%M%S-%f')).resolve()
        drivers = {MATRIX['fixtures'][m]['driver'] for m in models}
        if args.scenario and (len(drivers) != 1 or args.quick or
                              args.scenario not in SCENARIOS.get(next(iter(drivers)), ())):
            parser.error('--scenario needs fixtures of one provider that supports it, without --quick')
        isolate()
        return run(list(dict.fromkeys(models)), output, quick=args.quick, scenario=args.scenario)
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
    except Exception as error:
        print(f'ERROR: {error}', file=sys.stderr)
        sys.exit(1)
