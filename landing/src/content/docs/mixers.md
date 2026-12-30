---
title: Supported mixers
group: Start
order: 2
description: Which mixers work and what each one supports.
---

| Mixer | Status |
| --- | --- |
| Behringer X Air (XR18, XR16) | Supported. Tested on an XR18 with firmware 1.20. |
| Behringer X18, XR12, Midas MR18, MR12 | Not tested. The app connects to them. |
| Mackie DL32S | Supported. |
| Behringer X32, Midas M32 | Testing needed. Not yet tried on a real desk. |
| Behringer WING | Testing needed. Not yet tried on a real desk. |
| Soundcraft Ui12, Ui16, Ui24R | Testing needed. Not yet tried on a real mixer. |
| Allen & Heath Qu-16, Qu-24, Qu-32, Qu-Pac, Qu-SB | Testing needed. Not yet tried on a real desk. |
| Allen & Heath SQ-5, SQ-6, SQ-7 | Testing needed. Not yet tried on a real desk. |
| Allen & Heath Qu-5, Qu-6, Qu-7 | Testing needed. Levels, mutes, pan, sends and scene recall only. |
| Allen & Heath CQ-12T, CQ-18T, CQ-20B | Testing needed. Levels, mutes, pan, sends and scene recall only. |
| Allen & Heath dLive | Testing needed. Levels, mutes, sends, EQ, high-pass filter and scene recall. |
| PreSonus StudioLive Series III | Testing needed. Not yet tried on a real desk. |
| Yamaha TF1, TF3, TF5, TF-RACK, DM3 | Testing needed. Not yet tried on a real desk. |
| Yamaha CL1, CL3, CL5, QL1, QL5, DM7, DM7 Compact | Testing needed. Not yet tried on a real desk. |
| Mackie DL16S, DL32R | Not supported. Do not connect them. |

If you try OpenFader with a mixer marked "testing needed", try it with [Work offline](/docs/getting-started#try-it-without-a-mixer) first, then on the real desk before a service or show, not during one. Reports from real desks help.

## Check your mixer

OpenFader can compare your mixer with what it expects. The check only reads. It changes nothing on the mixer.

1. Connect to the mixer.
2. Open **Settings**, **Help**, then **Diagnostics**.
3. Press **Check** under **Check this mixer**. It can take up to five minutes, and it waits while somebody moves a control.
4. Press **Save result** and look at the file.
5. Use **Report a bug** in [Help](/docs/settings#help) and attach the file.

The file holds the model, the firmware version and the settings that did not match. It holds no channel or scene names, no network addresses and no serial numbers. OpenFader never sends it anywhere.

The check is not available for the DL32S.

## What works on X Air, DL32S, X32 and WING

Faders, mute, solo, pan, meters, channel names, gain, gate, compressor, EQ and sends. Each mixer uses its own fader scale, so the dB values in OpenFader match the desk.

Controls the mixer does not have are hidden. A control that cannot be used right now is greyed out, with the reason shown.

## What differs

| | X Air | DL32S | X32 / M32 | WING |
| --- | --- | --- | --- | --- |
| Effects slots | 4 | 4 | 8 | 16 |
| Effects on / bypass | Inserts | No | Inserts | Inserts |
| Input routing | Yes | Yes | Yes | Yes |
| Output routing | Yes | Yes | Yes | Yes |
| Mixer's own scenes | 64 snapshot slots | Stored show and show files | Scenes, snippets, cues, presets | Recall in **Settings**, **This mixer**, **Console controls** |
| Automatic virtual soundcheck | XR18 and MR18: Testing needed | Testing needed | Testing needed | Testing needed |

"Inserts" means OpenFader can take out an effect that is used as an insert and bring it back. See [On and bypass](/docs/effects#on-and-bypass).

## Connection details

Your device and the mixer need to be on the same network and subnet. If your network blocks these ports, OpenFader cannot reach the mixer.

| Mixer | Port |
| --- | --- |
| X Air | UDP 10024 (falls back to 10023) |
| X32 / M32 | UDP 10023 |
| WING | UDP 2223 for control, TCP 2222 for meters, UDP 2222 to find it |
| DL32S | TCP 50001 |
| Soundcraft Ui | TCP 80 |
| Allen & Heath Qu | TCP 51325. Qu-SB also TCP and UDP 51326 |
| Allen & Heath SQ, CQ, Qu-5/6/7 | TCP 51325, UDP 51320 to find an SQ or Qu. SQ-5 and SQ-6 also TCP and UDP 51326 |
| Allen & Heath dLive | TCP 51325 on the MixRack, TCP 51328 on the surface |
| PreSonus StudioLive | TCP 53000, UDP 47809 to find it, and a UDP port the app picks for meters |
| Yamaha | TCP 49280. DM7 also TCP 50368, CL and QL also TCP 50000 |

## Notes per mixer

**X Air.** Gain and phantom power are on inputs 1 to 8 of an XR16, and on inputs 1 to 4 of an XR12 or MR12.

**DL32S.** Loading can take up to 90 seconds. A few control ranges come from Mackie's manual rather than testing.

**WING.** Preamp controls only appear when the channel's source is a local or AES50 input. OpenFader has no stereo link switch for a WING.

**Input source.** On a Soundcraft Ui, the source of an input is shown. Switch it on the mixer. On an Allen & Heath Qu, it can be switched in the app.

**Soundcraft Ui.** Outputs have high-pass and low-pass filters and feedback suppression. A Ui24R also has automix.

**Allen & Heath Qu.** Scene names and effect settings are there on a Qu-SB with firmware 1.97 only.

**Allen & Heath SQ.** The mixer offers no meters and no solo over the network. Of the EQ, gate and compressor, only part can be controlled.

**Allen & Heath CQ.** The mixer accepts one MIDI connection over the network at a time. It does not tell whether a DCA or mute group is muted. To pan sends, turn **Follow Main LR Pan** off on the mixer.

**Allen & Heath dLive.** Add the MixRack by its address. The app uses the connection without encryption. The app finds the groups, auxes and matrices when it connects, so connect again after you change them on the mixer. The mixer offers no meters, pan, solo, gate or compressor over the network.

**PreSonus StudioLive.** Effect settings are not there yet. The effect returns are strips.

**Yamaha.** The mixer decides what an app can control over the network. A TF offers no gain, EQ, compressor or solo. CL, QL and DM7 offer their EQ, gate and compressor. On a CL or QL, set the hold and release times on the mixer. The [compatibility page](/compatibility) lists every model.
