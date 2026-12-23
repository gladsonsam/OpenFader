---
title: Recording
group: Recording
order: 11
description: Multitrack recording on a computer.
---

OpenFader can record every channel from your audio interface to a computer, and play takes back through the mixer for a [virtual soundcheck](/docs/virtual-soundcheck).

Recording only runs on a computer: Windows, Mac or Linux. A phone or tablet can control a computer's recorder remotely, but cannot record by itself. See [Control the recorder from a phone](#control-the-recorder-from-a-phone).

| Computer | Audio driver |
| --- | --- |
| Windows | ASIO. Install your interface's 64-bit ASIO driver. There is no fallback to other Windows audio drivers. |
| Mac | Core Audio. Allow microphone access when asked. |
| Linux | ALSA |

Up to 64 channels. Takes are saved as 24-bit WAV.

## Set up your audio interface

1. Tap **Tools**, then **Recorder**.
2. In the recorder, tap **Tools**, then **Recording setup**.
3. Under **Interface**, pick your interface. If it is missing, tap **Refresh interfaces**.

OpenFader remembers the interface on the recorder computer.

The recorder uses the interface's current sample rate. Set the rate, buffer size and clock in your interface's own control panel. If you change any of them, tap **Refresh interfaces** and pick the interface again.

## Record

1. Tap **Record** at the top to show the recording page.
2. Tap the red **Record** key. OpenFader names the take and records every input of the interface.
3. Tap **Stop**. The take stays open.

To choose a name before you record, tap **Tools**, then **New take**.

### Track names

Tracks take their names from the mixer when OpenFader can read which channel feeds which USB input. To change a name, open **Recording setup**, **Inputs**, and tap or hold an input. **Use mixer name** and **Use automatic names** go back to the names from the mixer. Names in existing recordings stay as they were.

Naming does not change the routing of the mixer.

### Listen to the inputs

**Monitor** in **Recording setup** plays the inputs you choose through an output of the recorder computer.

## Play back and move around

1. Tap **Playback** at the top.
2. Tap the name of the take to open **Takes**, then tap **Open** beside one.
3. Tap **Play**. OpenFader prepares the mixer, or asks you to confirm which outputs to use. See [Virtual soundcheck](/docs/virtual-soundcheck).

While a take is ready to play:

- Tap the waveform to jump to that point. **Tools**, **Go to time** takes an exact time.
- Hold and drag across the waveform to choose a **Loop range**. **Clear loop** in **Tools** turns it off.
- Pinch to zoom. Double-tap to show the whole take.

**Mixer** at the top left takes you to the normal mixer, so you can work on EQ, dynamics and levels during playback. **Tools**, **Return to live** brings back the live inputs and keeps those changes.

You can link a mixer snapshot to a take with **Link mixer snapshot**. It is only recalled when you choose **Recall linked snapshot…**.

## Export a take

1. If a soundcheck is running, tap **Tools**, then **Return to live**.
2. Open **Takes**, tap the take and tap **Export**.
3. Choose **Separate tracks** for one WAV file per channel, or **Stereo mix** for one stereo WAV file.
4. Pick a folder and wait for the message that the take is exported. Long takes can take several minutes.

Stereo mix combines every recorded track at equal level, centered. If the combined signal would clip, OpenFader reduces the level of the entire mix to prevent clipping. It does not include the mixer's live fader settings, EQ, dynamics or effects. It does not assume any recorded channel is a master output.

Exports use 24-bit WAV, with RF64 for files over 4 GiB. Your audio software must support RF64 for those files, and the destination drive must support large files (FAT32 does not). Separate tracks also include the channel names and a file OpenFader needs to import them again.

## Import a take

Open **Takes** and tap **Import take**. Choose **Multichannel WAV file**, **Native take folder** or **Folder of mono WAV tracks**. A folder of mono tracks must have come from OpenFader.

Export and import only work on the computer itself, not from a phone.

## Control the recorder from a phone

On the computer:

1. In the recorder, tap **Tools**, then **Web access**.
2. For the OpenFader app, tap **Access settings**, then **Enable**. For a browser, tap **Start web access** and note the **Browser address**.
3. Set a **Server password** in **Access settings** if you want one.

On the phone or tablet:

1. Tap **Discover** on Connections and connect to the computer, or open the browser address. If the computer does not appear, tap **Add manually** and enter its address.
2. Enter the server password if asked.

The phone can now record, stop, play and run soundchecks on the computer. To disconnect a device, use **Revoke** under **Authorized clients** in **Access settings**.

To let someone join by scanning a code, see [Joining with a code](/docs/joining).

## Limits

- The mute and solo keys on the tracks do not work yet.
- There are no markers yet.
- A take marked **Recovery needed** was interrupted, for example because the interface was unplugged. **Recover** in **Takes** keeps the audio up to the last saved point.
- Recording and playback have not been tested with every interface and mixer.

## Messages you might see

| Message | What to do |
| --- | --- |
| No usable ASIO interfaces found... | Install the interface's 64-bit ASIO driver, connect it, close other audio programs, then tap **Refresh interfaces**. |
| No interface is set to ... Hz, the take's rate. | Set the interface to that sample rate, then press **Play** again. |
| ...layout changed; refresh and select the interface again | You changed the settings of the interface. Refresh and pick it again. |
| Recorder host unavailable. | The recorder is not running. Restart OpenFader on the recorder computer. |
