#!/usr/bin/env python3
"""Report exact-zero runs in PCM loopback WAVs; silence is not proof of loss.

Example: python3 scripts/check-monitor-wav.py cable.wav --min-run-ms 5
Use a continuous known test signal. Compare reported times with the untouched
multitrack and host monitor counters; intentional silence must be excluded.
Handles PCM16/24/32 WAV, including segments supplied in chronological order.
"""
import argparse
import json
import math
import wave


def inspect(paths, minimum_ms):
    layout = None
    offset = 0
    runs = []
    starts = []
    longest = []
    peaks = []
    squares = []
    zero_counts = []

    def finish(channel, end):
        start = starts[channel]
        if start is not None:
            count = end - start
            longest[channel] = max(longest[channel], count)
            if count * 1000 >= minimum_ms * layout[1]:
                runs.append({'channel': channel + 1, 'start_frame': start,
                             'frames': count, 'start_seconds': start / layout[1],
                             'duration_ms': count * 1000 / layout[1]})
            starts[channel] = None

    for path in paths:
        with wave.open(str(path), 'rb') as wav:
            current = (wav.getnchannels(), wav.getframerate(), wav.getsampwidth())
            if wav.getcomptype() != 'NONE' or current[2] not in (2, 3, 4):
                raise ValueError('Expected uncompressed PCM16/24/32 WAV')
            if layout is None:
                layout = current
                starts = [None] * layout[0]
                longest = [0] * layout[0]
                peaks = [0] * layout[0]
                squares = [0] * layout[0]
                zero_counts = [0] * layout[0]
            elif current != layout:
                raise ValueError('All segments must share channel count, rate and PCM width')
            channels, _, width = layout
            while data := wav.readframes(4096):
                frame_bytes = channels * width
                for frame in range(len(data) // frame_bytes):
                    for channel in range(channels):
                        index = frame * frame_bytes + channel * width
                        value = int.from_bytes(data[index:index + width], 'little', signed=True)
                        peaks[channel] = max(peaks[channel], abs(value))
                        squares[channel] += value * value
                        if value == 0:
                            zero_counts[channel] += 1
                            if starts[channel] is None:
                                starts[channel] = offset + frame
                        else:
                            finish(channel, offset + frame)
                offset += len(data) // frame_bytes
    if layout is None:
        raise ValueError('At least one WAV is required')
    for channel in range(layout[0]):
        finish(channel, offset)
    scale = 2 ** (layout[2] * 8 - 1)
    return {'files': [str(p) for p in paths], 'frames': offset, 'sample_rate': layout[1],
            'duration_seconds': offset / layout[1], 'pcm_bits': layout[2] * 8,
            'channels': [{'channel': i + 1, 'peak_dbfs': 20 * math.log10(p / scale) if p else None,
                          'rms_dbfs': 10 * math.log10(squares[i] / offset / scale ** 2) if squares[i] and offset else None,
                          'zero_frames': zero_counts[i], 'longest_zero_run_frames': longest[i]}
                         for i, p in enumerate(peaks)],
            'zero_runs': runs,
            'interpretation': 'Diagnostic only: correlate with source audio and counters; silence may be intentional.'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('wav', nargs='+')
    parser.add_argument('--min-run-ms', type=float, default=5.0)
    args = parser.parse_args()
    if not math.isfinite(args.min_run_ms) or args.min_run_ms <= 0:
        parser.error('--min-run-ms must be positive and finite')
    try:
        print(json.dumps(inspect(args.wav, args.min_run_ms), indent=2, allow_nan=False))
    except (OSError, EOFError, ValueError, wave.Error) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    main()
