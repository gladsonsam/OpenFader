---
title: Mixing
group: Mixer
order: 4
description: Faders, mutes, pages and monitor mixes.
---

The mixer screen is a row of channel strips with the master strip fixed on the right. On a tablet or computer there is also a sidebar with pages, mute groups and outputs.

![The mixer screen on a tablet](/screenshots/ipad-2026-11-07/mixing-framed.png)

## Channel strips

Each strip has, from top to bottom:

- gain, EQ and dynamics previews when the strip is tall enough (tap a preview to open [channel processing](/docs/channel-processing))
- a pan bar
- **Mute**
- the fader, with the meter beside it
- **Solo**
- the channel name, number and icon

A fader showing `-` is still waiting for the mixer.

### Faders

- **Drag the fader cap** up or down. Only the cap moves the fader, so you can still scroll the strips sideways without bumping a level.
- **Tap the cap**, or beside it, to select the channel. Its level shows in the top bar.
- **Hold the cap, then drag** to move it in fine steps.
- **Double-tap the cap** to set it to unity (0 dB). This works only when the level is already within 12 dB of it, and not while the channel is muted.
- **Tap the level in the top bar** to type an exact value. The range is that of your mixer's fader.

The meter marks the range from -12 dB to 0 dB, with a clip light on top. In the Light appearance the level also turns amber above -12 dB and red above 0 dB.

### Mute, solo and pan

- Tap **Mute**. It turns red when the channel is muted.
- Hold **Mute** to lock it, so that nobody taps it by accident. Hold it again to unlock it.
- Tap **Solo**. **Clear solos** turns every solo off. It is in the sidebar, or in the top bar while a channel is soloed.
- Drag the pan bar left or right. It snaps to centre, and a double-tap centres it.

### Mouse

Right-click a channel for everything you can do with it: open it, change its settings, mute, lock the mute, solo, set the fader to 0 dB, center the pan, copy and paste its processing, choose several channels, or edit the mixer at that place. It also selects the channel. The main strip has a menu as well.

### Keyboard

On a computer, select a channel and use these keys. They work on the selected channel until you go to a control with Tab.

| Key | Does |
| --- | --- |
| Up / Down | Nudge the fader. Hold Shift for fine steps |
| Left / Right | Select the next or previous channel |
| M | Mute |
| S | Solo |
| Ctrl+Z, or Cmd+Z on a Mac | Undo |
| Tab | Go to the next control. A line shows where you are |
| Enter or Space | Press it |
| Arrows | Change its value, or go to another control |
| F6 / Shift+F6 | Go to the next or previous area: strips, main strip, sidebar, top bar |
| Page Down / Page Up | Go to the same control of the next or previous channel |
| Shift+F10 or the menu key | Same as holding it |
| Escape | Back to the strips, or close the open page |

The recorder has [keys of its own](/docs/recording#keyboard). The same lists are in **Settings**, **Help**, **Keyboard**.

## Undo

Tap **Tools**, then **Undo** to take back your last change. The tile shows what it takes back, for example **Lead Vocal fader**. Tap again for the change before it, up to 50. The tile is there only while there is something to take back.

- It works for faders, mutes, pan, sends, EQ, gate and compressor, also on outputs. One drag is one change.
- It also works for the name, color and icon of a channel, and for putting it in a DCA or mute group.
- **Copy mix** and **Pre/post** for a whole mix are one change each. So is a paste or a preset on a channel.
- It takes back only what you changed on this device. If something was changed again since, for example on another device, it stays as it is and a notice says so.
- Gain, phantom power, stereo links, routing and scenes are not taken back. A prepared show has its own **Undo** in [Scenes](/docs/scenes#preparing-a-show).
- The list is empty after a recall and when the mixer disconnects.

To have it at hand, add a button for it in **Edit mixer**, **More**, **Buttons**, or give it a key on a [MIDI control surface](/docs/midi).

## Pages

Your mixer brings its own pages, such as inputs 1 to 16 or the effects returns. You can add pages with your own channels in your own order, for example just the vocal mics. The main strip stays where it is on every page.

To open a page, tap the page button in the top bar. On a tablet or computer the pages are also in the sidebar.

To make a page:

1. Tap **Tools**, then **Edit mixer**. You can also hold an empty place on the mixer.
2. Open **Pages** and tap **New page**.
3. Choose **Row of strips**, **Copy**, or a page by channel name: **Vocals**, **Drums**, **Band** or **Stream**. **Your own** is for a page you put together piece by piece. See [Your own pages](/docs/own-pages).
4. Open **Channels**. Tap a channel to show or hide it, or drag it to its place.
5. Tap **Done**.

In **Pages** you can also rename a page, give it a color or hide it. **More** has the rest, such as **Delete page**, **Copy page** and **Show on every mixer**.

To take pages to another device, tap **More**, then **Copy pages as text**. On the other device, use **Import pages** and paste the text. On another mixer model, channels are matched by name first, then by number.

If a page has a channel the connected mixer does not have, that channel is left out.

## Edit mixer

**Edit mixer** changes what the mixer screen shows. The mix does not change while you edit. **Undo** and **Redo** step through your changes, **Cancel** drops them and **Done** keeps them.

Hold a key in a bar, a page in the sidebar or a button of your own to start editing at that place.

- **Strips:** choose what a strip shows. Under **Change**, **This page** or **Every page** sets where it counts. With **Selected channels** you tap strips and change only those; **More**, then **Same as the page** puts them back. **Start from** has ready-made strips: **Full**, **Essential**, **Monitor** and **Phone**.
- **Channels:** choose the channels of the page and their order. **Add a space** puts a gap between strips.
- **Pages:** make, order, color, hide and delete pages. **More** there has **Channel names**, [Several channels](#several-channels), **Group members** and **Mute groups**.
- **Bars**, under **More**: choose which keys go in the **Toolbar**, in the **Sidebar** or **Not on a bar**. You can also pin channels to every page and add a bar with the meters of all channels. **Sides** moves the sidebar or the main strip to the other side.
- **Buttons**, under **More**: add a button to the page, to the sidebar or to a strip. See [Your own buttons](/docs/own-pages#your-own-buttons).

To use the same bars and strips again, keep them under a name with **Saved bars and strips** in **Bars**. To keep several layouts, save one to a file or go back to an earlier one, use [Mixer page](/docs/settings#mixer-page) in **Settings**.

## Several channels

Change many channels in one step.

1. Tap a channel name on the mixer, then **Several channels**. It is also in **Edit mixer**, **Pages**, under **More**.
2. Tap the strips. **All** and **None** choose them together.
3. Choose what to change: **Color**, **Groups**, the **Fader** in steps, **Mute** or **Settings**.
4. Tap **Undo** to take back the last change, or **Done** to finish.

## Monitor mixes

Pick a bus and the faders turn into sends to that bus, so you can mix someone's monitors with the same faders.

1. Tap the name of the main strip and pick a mix. On a tablet or computer the mixes are also in the sidebar.
2. The top bar now reads **Send to** and the name of the bus. The main strip becomes the master of that bus.
3. To go back to the main mix, pick the main output again.

**Mix tools**, under **More** in the list of mixes, has actions for the open mix. Which ones you get depends on the mixer.

- **Copy mix** copies the level, pan, pre/post and on/off of every send to another mix. You see the changes first and choose the channels.
- **Pre/post** sets all sends of the mix at once. It reads **Mixed** when they differ.
- **Presets** saves the mix on this device and brings it back. You can also import and export presets.
- **Groups** moves several channels of the mix together. In a mix other than the main mix, **On faders** puts the groups on the faders. When a computer with OpenFader shares the mixer, it keeps the groups of every mix for all devices that may see the mix and its channels. Changing them needs **Full access**. Groups that this device already has can be shared at once, or later with **More**, **Share group**. Without such a computer, or with an older version on it, they are saved on this device.
- **Mix draft** is for the main mix. Change levels and mutes without sending them, compare them with the mixer, then apply what you choose.

**Copy mix** and **Pre/post** ask before they change anything. **Undo** takes each back in one step.

Musicians can control their own mix from a phone. See [Joining with a code](/docs/joining).

Picking a subgroup does not turn the faders into sends.

## Gain on the faders

To set the gain of several channels, tap the name of the main strip, then **More**, then **Gain**. The faders now set the gain and the meters show the input level. Tap the name of the main strip again, or **X** in the top bar, to go back. **Gain** is there only when your mixer allows it.

## Monitor, talkback, oscillator and USB player

**Tools**, **Monitor** has the monitor output of the mixer, with its talkback, oscillator and USB player. It shows only what the connected mixer has.

- A row under a part, named **Settings** or after its first setting, has the rest, such as **Dim on PFL**, whether a solo is heard before or after the fader, and how much talkback dims the sound.
- The talk key is on while you hold it. **Talk key** sets whether it works by **Hold**, **Tap** or **Both**. It goes off when you leave the page or the app.
- While an oscillator runs, a key in the top bar stops it from any page.
- The player plays from the USB drive in the mixer. Where the mixer can record to the drive, it also has **Record**. It keeps going when you close the app.

## Mute groups and DCAs

If your mixer has mute groups, tap a group under **Mute** in the sidebar to turn it on or off. Without a sidebar, use **Tools**, **Edit mixer**, **Pages**, **More**, **Mute groups**.

To change which channels are in a DCA, right-click its strip and choose **Open channel**, or tap its name and then the sliders icon. Then tap the channels. For every group, mute groups included, tap **Tools**, **Edit mixer**, **Pages**, **More**, **Group members**. You can also do it on the **Input** page of [channel processing](/docs/channel-processing).

DCAs show up as their own strips when the mixer has them. To put the channels of a DCA on the faders, hold its name, or right-click its strip and choose **Show its channels**. Tap its name with the **X** in the top bar to go back. If you chose another action for **Hold** in **Touching a channel name**, holding does that.

## Channel names

Tap a channel name on the mixer to open its settings. Hold it to change the icon, except on a DCA with channels. To name many channels, choose **All channel names** under **More** there. The same list is **Channel names** in **Edit mixer**, **Pages**, under **More**. You can choose what tap, double tap and hold do in **Settings**, **Look and controls**, **Touching a channel name**.

## Stereo pairs

Open the channel settings, tap **More**, then tap the key that links the channel with its neighbor, for example **Link 1–2**. On a linked pair the same key reads **Unlink 1–2** and unlinks them. A linked pair shows as one strip numbered like `1–2`. Moving its fader moves both channels.

## Phone layout

On a phone there is no sidebar. Pages are in the top bar, mixes open from the name of the main strip, and the other screens are under **Tools**.

![The mixer on a phone](/screenshots/ipad-2026-11-07/mixer-phone-detail.png)

## Meters

For a bigger view of levels, tap **Tools**, then **Meters**.

![The Meters screen](/screenshots/ipad-2026-11-07/meters-framed.png)

Peak hold time, clip hold and meter refresh rate are in **Settings**, **Look and controls**, **Meters**.
