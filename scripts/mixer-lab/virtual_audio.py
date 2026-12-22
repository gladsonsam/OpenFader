"""A virtual USB interface for the lab host, made of standard ALSA plugins.

It needs no sound card, kernel module or system configuration: only a process
started with this configuration can see it. Captured audio is silence and
played audio is discarded. The null device has no clock, so playback runs
through a pipe that this module reads at the sample rate.
"""
from pathlib import Path
import shlex
import sys
import time

CHANNELS = 18
RATE = 48000
# The host opens the null device with its highest channel count and first
# sample format: 64 channels of 8 bits.
BYTES_PER_SECOND = 64 * RATE


def write_config(path, name):
    clock = shlex.join([sys.executable, str(Path(__file__).resolve())])
    clock = f'|exec {clock}'.replace('\\', '\\\\').replace('"', '\\"')
    bindings = '\n'.join(f'        bindings.{n} {{ slave usb channel {n} }}' for n in range(CHANNELS))
    path.write_text(f'''\
defaults.pcm.minperiodtime 10000
pcm.null {{ type null }}
pcm.openfader_lab {{
    type asym
    capture.pcm {{
        type multi
        slaves.usb {{ pcm null channels {CHANNELS} }}
{bindings}
    }}
    playback.pcm {{
        type file
        slave.pcm null
        format raw
        file "{clock}"
    }}
    hint {{ show on description "{name}" }}
}}
''')


def pace(stream, rate):
    start, total = time.monotonic(), 0
    while data := stream.read(65536):
        total += len(data)
        ahead = start + total / rate - time.monotonic()
        if ahead > 0:
            time.sleep(ahead)
        else:
            start -= ahead


if __name__ == '__main__':
    pace(sys.stdin.buffer.raw, BYTES_PER_SECOND)
