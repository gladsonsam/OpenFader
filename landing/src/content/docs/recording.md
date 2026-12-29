---
title: Recording
group: Recording
order: 11
description: Multitrack recording on a computer.
---

OpenFader can record every channel from your audio interface to a computer, and play takes back through the mixer for a [virtual soundcheck](/docs/virtual-soundcheck).

Recording only runs on a computer: Windows or Linux. A phone or tablet can control a computer's recorder remotely, but cannot record by itself. See [Control the recorder from a phone](#control-the-recorder-from-a-phone).

| Computer | Audio driver |
| --- | --- |
| Windows | ASIO. Install your interface's 64-bit ASIO driver. There is no fallback to other Windows audio drivers. |
| Linux | ALSA |

Up to 64 channels. Takes are saved as 24-bit WAV.

An X32 with an X-LIVE card and a WING with a WING-LIVE card can also record to their own SD card. That needs no computer. Open **Settings**, **This mixer**, **Console controls**, then the page of the card.

## Set up your audio interface

1. Tap **Tools**, then **Recorder**.
2. Open the menu with the three dots and tap **Audio interface**. On an upright phone it is at the bottom.
3. Pick your interface. If it is missing, tap **Refresh**.

OpenFader remembers the interface on the recorder computer.

The recorder uses the interface's current sample rate. Set the rate, buffer size and clock in your interface's own control panel. If you change any of them, tap **Refresh** and pick the interface again.

## Record

1. Tap **Recording** at the top.
2. Tap the red **Record** key. OpenFader names the take and records every input of the interface.
3. Tap **Stop**. The take stays open.

The recorder shows how much recording time is left on the disk. It stops by itself before the disk is full. The computer does not go to sleep by itself while it records. Closing the lid of a laptop can still end a recording.

If the interface is unplugged, the recording ends and the take is saved up to that moment. Plug it in again and tap **Record** for a new take.

To record on another disk, open **Audio interface** and tap **Change** beside **Recordings folder** on the recorder computer. New takes go there. Earlier takes stay where they are. While their disk is not connected, **Takes** shows them dimmed, and you can use them again once it is back. The folder cannot be on the network. If the folder is not there, OpenFader says so and does not record on another disk instead.

A short dropout does not end the recording. **Dropouts** counts them. If OpenFader or the computer is shut down while it records, the next start saves the take up to the last saved point and says so.

To delete a take, open it, then choose **Delete take…** in the menu with the three dots. This removes its audio from the recorder computer and cannot be undone.

To choose a name before you record, choose **New take** in the menu with the three dots. To change it later, tap **Playback**, then the name of the take. In **Takes**, tap the take and tap **Rename**.

### Track names

Tracks take their names from the mixer when OpenFader can read which channel feeds which USB input. To change a name, tap **Audio interface**, open **Inputs**, then hold or right-click an input. Tap **Save name** to keep it. **Use mixer name** and **Use automatic names** go back to the names from the mixer. Names in existing recordings stay as they were.

Naming does not change the routing of the mixer.

### Listen to the inputs

**Input monitor** plays the inputs you choose through an output of the recorder computer. It is there only when that computer runs Windows.

## Play back and move around

1. Tap **Playback** at the top.
2. Tap the name of the take to open **Takes**, then tap **Open** beside one.
3. Tap **Play**.

If OpenFader can switch the inputs of your mixer, the take plays through the mixer. See [Virtual soundcheck](/docs/virtual-soundcheck). Otherwise you hear the take from the recorder computer. If its interface has more than two outputs, choose **Listen here** or **Through the mixer** first. On a phone or tablet the first one is **Listen**.

**Listen here** needs no mixer. All tracks play at equal level, centered, on the first two outputs of the interface. If that is the interface of a mixer, they arrive on its first two USB inputs. The interface can have another sample rate than the take. Tap **Close** when you are done. On Windows the output needs an ASIO driver.

While a take is open:

- Tap the waveform to go to that point. Before you tap **Play**, this is where the take will start. **Go to time** in the menu takes an exact time once the take is playing or paused.
- Pinch to zoom, or hold Ctrl (Cmd on a Mac) and turn the mouse wheel. On a touch screen, double-tap to show the whole take.
- The view follows the position. Scroll sideways to look at another part. It follows again when you jump to a point or start playback.

To repeat one part, hold and drag across the waveform, or enter the times in **Loop range** in the menu. With a mouse, just drag. You can do this before you tap **Play**. OpenFader keeps the range of each take until it quits. **Clear loop** in the menu removes it. While a take plays, every connected device shows the same loop.

To hear only some tracks, use **M** (mute) and **S** (solo) beside the names. On a small screen, tap the name of the track. **All on** brings them all back. This changes only what is played, not the take, and it is forgotten when OpenFader quits.

**Mixer**, the OpenFader logo at the top left, takes you to the normal mixer, so you can work on EQ, dynamics and levels during playback. **Return to live** brings back the live inputs and keeps those changes.

On mixers with snapshots, the menu also has **Link mixer snapshot**. The snapshot is only recalled when you choose **Recall linked snapshot…**.

If the open take is too quiet or too loud, set its **Take gain** in **Audio interface**, **Interface**. It counts for playback and export.

### Markers

Markers show where a song starts. When a mixer snapshot or scene is loaded while recording, a marker with its name is added. To add your own, tap the flag beside **Record** or **Play**. On a very small screen it is in the menu with the three dots. While recording it marks that moment, in a finished take the play position.

- Tap a marker above the tracks to go to it. Before you tap **Play**, the take will start there.
- Hold it, or right-click it, for **Loop**, **Rename** and **Delete**. **Loop** repeats the part up to the next marker.
- With a mouse, drag it to another place.

If the file with the markers is damaged, OpenFader says so once, keeps that file and goes on with the markers it can read.

### Mouse

| Mouse | Does |
| --- | --- |
| Click | Go there. A click outside a loop turns the loop off |
| Drag | Mark a part to loop. Drag its ends to change it |
| Shift+click | Loop up to there |
| Double-click | Loop the part between two markers. On a marker, rename it |
| Right-click | Open a menu for the place, the marker, the track, the take or the overview |
| Drag the triangle | Move the play position |
| Ctrl+wheel | Zoom. Cmd on a Mac |
| Shift+wheel, or drag with the middle button | Scroll sideways |
| Ctrl+click on **S** | Hear only that track |

What you drag snaps to markers and to the play position. Hold Shift to place it freely. On a touch screen, hold a place, a marker or the name of a track for the same menu.

### Keyboard

On a computer, these keys work in the recorder. None of them starts or stops a recording.

| Key | Does |
| --- | --- |
| Space | Pause or resume the take. Tap **Play** to start it the first time |
| Left / Right | Move 5 seconds. Hold Shift for 1 second |
| Home / End | Go to the start or the end |
| + / - | Zoom |
| Z | Show the loop or the whole take, and back |
| F | Follow the position |
| L | Loop on or off |
| Up / Down | Select a track |
| M / S | Mute or solo the selected track |
| K | Add a marker. Also while recording |
| [ / ] | Go to the previous or next marker |
| Ctrl+Z, or Cmd+Z on a Mac | Undo your last change of a marker or the loop, unless it was changed on another device since. Also in the menu with the three dots |

After you go to a control with Tab, Space and the arrows work on that control until you click somewhere.

## Export a take

1. If a soundcheck is running, tap **Return to live**. If you are listening to a take, tap **Close**.
2. Tap the name of the take to open **Takes**, tap the take and tap **Export**.
3. If you marked a **Loop range** in this take, choose whether to export that part or the **Whole take**. This is how to get one song out of a long take. If the take has markers, **By marker** exports every part between two markers at once.
4. Choose **Separate tracks** for one WAV file per channel, or **Stereo mix** for one stereo WAV file.
5. Pick a folder and wait for the message that the take is exported. Long takes can take several minutes. **Cancel** beside the progress ends the export and removes what was written.

The file or folder is named after the day, the time and the take, for example **2026-12-20 10-02 Take 1 mix.wav**. Separate tracks carry the number and name of the channel, for example **01 Kick.wav**. Keep these names if you want to import the folder again. Older versions of OpenFader cannot import it.

**By marker** makes one folder. Each part in it has the number and name of the marker it starts at, for example **03 Second song.wav**, and what comes before the first marker is **00 Start**. With **Separate tracks** each part is a folder of its own that can be imported. All parts of a stereo mix keep the same level against each other.

Stereo mix combines the tracks at equal level, centered. Tracks you muted are left out. If you soloed tracks, only those are in it. Separate tracks always include all of them. If the combined signal would clip, OpenFader reduces the level of the entire mix to prevent clipping. It does not include plugins, or the mixer's live fader settings, EQ, dynamics or effects. It does not assume any recorded channel is a master output.

Exports use 24-bit WAV, with RF64 for files over 4 GiB. Your audio software must support RF64 for those files, and the destination drive must support large files (FAT32 does not). Separate tracks also include the channel names and a file OpenFader needs to import them again. They have no plugins in them.

**To another computer** is there when a take has plugins, markers or a gain. It makes a folder that keeps them, for **OpenFader take folder** under **Import take**. The other computer needs the same plugins installed.

## Import a take

Tap **Playback**, then the name of the take, and tap **Import take**. Choose **Multichannel WAV file**, **OpenFader take folder** or **Folder of separate tracks**. A folder of separate tracks must have come from OpenFader. A WAV file can have 1 to 64 channels, in 16, 24 or 32-bit PCM.

Export and import only work on the computer itself, not from a phone.

## Plugins

OpenFader can run VST3 and CLAP effects on the tracks of a take and on live inputs. This is new and has not been tested with many plugins. Try yours before you need them in a show.

Plugins run on the recorder computer, in the desktop app. They are not there in the container. VST2 plugins, 32-bit plugins and instruments do not work.

1. In the recorder, open the menu with the three dots and tap **Plugins**. In **Playback** you get the tracks of the open take, in **Recording** the inputs.
2. The first time, OpenFader looks for plugins in the usual folders. This can take a while.
3. Choose a channel and tap **Add plugin**.

A take plays with its plugins. The recording itself never changes: you can turn plugins off or remove them at any time. New recordings are always made without plugins.

If a plugin crashes, its channel goes on without it.

### Live insert

**Live insert** sends an input of the interface through its plugins to an output of the same interface. This adds delay, which the app shows. The delay of the interface comes on top.

Before you turn one on, make sure that the output does not come back into the same input on the mixer. That makes feedback. OpenFader does not check or change anything on the mixer. Start with a low level.

**Stop inserts** turns all of them off at once. It is also there on phones and tablets that are connected to the recorder. Turn on the first live insert before you record, because it cannot be started during a recording. After a restart they are all off.

VST is a registered trademark of Steinberg Media Technologies GmbH.

## Control the recorder from a phone

On the computer:

1. Open **Settings**, then **Sharing**.
2. For the OpenFader app, switch on **OpenFader apps**. For a browser, switch on **Web browsers** and note the address.
3. Set a **Password** there if you want one.

On the phone or tablet:

1. Tap **Discover** on Connections and connect to the computer, or open the browser address. If the computer does not appear, use **Add manually**.
2. Enter the password if asked.
3. If the phone shows **View only**, tap **Device waiting** on the computer and choose **Full access**.

With full access the phone can record, stop, play and run soundchecks on the computer. To disconnect a device, tap the bin next to its name in **Settings**, then **Sharing**.

To let someone join by scanning a code, see [Joining with a code](/docs/joining).

## Limits

- A take marked **Cut short** was interrupted and could not be saved by itself. **Recover** in **Takes**, on the recorder computer, keeps the audio up to the last saved point.
- Recording and playback have not been tested with every interface and mixer.

## Messages you might see

| Message | What to do |
| --- | --- |
| No ASIO driver found. Install the one of your interface. | Install the interface's 64-bit ASIO driver, connect it, close other audio programs, then tap **Refresh**. |
| Set the interface to ... Hz for this take, then tap Play. | A soundcheck needs the same sample rate. Change it in the interface's control panel, tap **Refresh**, pick the interface again, then tap **Play**. |
| This take needs an interface at ... Hz. Set one, then tap Play. | The same, when more than one interface is found. |
| No ASIO output found. Connect such an interface, then tap Play. | Install the ASIO driver of your interface. The normal Windows outputs cannot play takes. |
| The interface changed its setup... | You changed the settings of the interface. Tap **Refresh** and pick it again. |
| Another recording has just begun. | Somebody else tapped **Record** first. That recording runs. |
| No connection to the recorder computer... | Check that the computer is on and in the same network, and that OpenFader runs on it. |
