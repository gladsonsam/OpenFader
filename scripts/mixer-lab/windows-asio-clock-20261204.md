# Windows ASIO clock investigation, 2026-12-04

Status: unresolved. This is developer evidence, not a hardware acceptance pass.

The installed 0.1.5 capture helper, Mackie DL32S, driver 5.70.0.0 x64,
48 kHz, 512-frame buffers and Safe Mode enabled reproduced monitor starvation.
The original helper SHA-256 is
`AFADA01E46BE7A667650F0F85F6057A5EF4D3F764AAFD40EB458E7A98DEDBFD2`.
Temporary optimized diagnostic builds used the unchanged audio implementation
from checkout `7e46d07a1655b61f91e113cea7cd4220ca1ea5d4` and external CPAL/asio-sys
instrumentation. These builds were removed after testing.

## Measurements

- CPAL 0.18.2's repeated-buffer-index guard never fired. The raw callback rate
  was already below the expected 93.75 callbacks per second.
- A 2,504-callback trace delivered 47,318.79 frames per wall-clock second.
  Every driver sample-position delta was 512, with valid time-info flags 7.
  Median callback interval was 10.9934 ms; maximum was 13.0175 ms.
- Safe Mode off delivered 47,315.83 frames/s. Disabling the helper's timer
  resolution throttling did not improve the rate.
- Suppressing per-callback ASIOOutputReady delivered 47,317.22 frames/s.
- Opening explicitly zeroed stereo ASIO output buffers alongside capture
  delivered 47,171.25 frames/s over 76.16 seconds.
- A minimal standalone asio-sys 0.4.0 host, whose callback only incremented an
  atomic counter, delivered 47,142.14 frames/s over 30.04 seconds. It contained
  no CPAL or OpenFader capture/monitor processing. It still used the same
  asio-sys wrapper and ASIO SDK, so it was not independent of all host code.
- Switching Zoom to Realtek, releasing OBS Desktop Audio and closing FreeShow
  did not fix the standalone probe: 46,936.98 frames/s over 30.05 seconds.
  The attempted Windows default-device switch had not applied, so this was not
  proof that every DL32S render client was released. Legacy bufferSwitch
  negotiation also failed to fix it: 46,896.26 frames/s over 30.05 seconds.
- The coordinating investigation subsequently tested an independent PortAudio
  ASIO host through Python sounddevice (`SD_ENABLE_ASIO=1`), with OpenFader
  stopped and its local host shut down successfully. At 32 channels, 512-frame
  buffers and configured 48 kHz, 2744 callbacks delivered 46,814.82 frames/s over
  a 30-second callback interval, without PortAudio status flags. This reproduces
  the rate fault outside the shared asio-sys wrapper. Evidence is
  `portaudio-asio-probe.py`, `portaudio-asio-probe.json` and its output log in the
  parent Windows diagnostic directory. OpenFader was relaunched afterwards.

These results rule out the repeated-index guard and OpenFader sample processing
as sufficient explanations for this reproduction. The independent PortAudio
result also rules out a fault confined to the shared asio-sys host wrapper.
These tests implicate the lower capture/driver path; they do not prove a specific
driver or hardware defect.
Increasing the monitor queue or resampler drift allowance would conceal symptoms
without establishing correct capture delivery.

## Evidence and restoration

Windows evidence directory:
`C:\scripts\diagnostics\2026-12-04-audio\native-asio`.
It contains callback CSVs, summaries, standalone probe results, a diagnostic
source archive, binary/data checksums, the original helper backup and a full
`findings.txt`. Existing preceding service and signal-test evidence is in its
parent directory. No program tones or recordings were made by this investigation;
the temporary duplex experiment emitted digital silence only.

The original helper and 512-frame/Safe Mode settings were restored. The saved
monitor resumed automatically on channels 31/32 at +12.076 dB into its existing
CABLE output. Recording remained stopped. Return 1 remained muted at its original
fader value. Monitoring remained impaired: resumed endpoint activity is not a
signal-health pass.

A scoped USB audio-function restart was denied by Windows permissions. Normal
UAC elevation could not be operated through the secure desktop and expired;
there was no successful reset and no reboot. Existing SSH credentials also did
not authenticate. Other application routing was managed separately by the
coordinating investigation.

## Remaining verification

1. Obtain authorized admin access and restart only the USB audio function.
2. Repeat the minimal probe against the reported sample rate.
3. If timing recovers, verify sustained raw multichannel capture and independent
   cable capture with program audio, including waveform continuity and counter
   deltas. A reset alone is not a durable fix or a hardware acceptance pass.
4. If timing remains wrong, investigate driver/USB clock delivery before
   changing generic monitor behavior. The independent PortAudio comparison
   already reproduced the rate shortfall.

Follow-up product recommendation: separate endpoint-open status from signal
health. Use post-priming underrun/drop counter deltas and sustained queue/drift
state to show a compact interruption indicator, with details on request and a
clean recovery window. Do not alarm solely on cumulative startup priming counts.
