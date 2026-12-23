---
title: Mixing
group: Mixer
order: 4
description: Faders, mutes, pages, banks and monitor mixes.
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
- **Tap the cap** to select the channel. Its level shows in the bar at the top of the screen.
- **Hold the cap, then drag** to move it in fine steps.
- **Double-tap the cap** to set it to unity (0 dB). This works when the level is already within 12 dB of it.
- **Tap the level in the top bar** to type an exact value, from -60 to +10 dB.

The meter is green below -12 dB and amber from -12 dB to 0 dB, with a clip light on top.

### Mute, solo and pan

- Tap **Mute**. It turns red when the channel is muted.
- Tap **Solo**. **Clear solos** turns every solo off. It is in the sidebar. Without a sidebar it comes into the top bar while a channel is soloed.
- Drag the pan bar left or right. It snaps to centre, and a double-tap centres it.

### Keyboard

On a computer, select a channel and use:

| Key | Does |
| --- | --- |
| Up / Down | Nudge the fader. Hold Shift for fine steps |
| Left / Right | Select the next or previous channel |
| M | Mute |
| S | Solo |

## Banks

Banks are groups of channels, such as inputs 1 to 16 or the effects returns. The banks you see come from the mixer you are connected to, so their names and number change from mixer to mixer. The **All** bank shows every input and return.

To switch bank, tap the page button in the top bar, or swipe the strips sideways.

## Pages

A page is your own set of channels in your own order, for example just the vocal mics. The main strip stays where it is on every page.

To open a page, tap the page button in the top bar. On a tablet or computer the pages are also in the sidebar.

To make one:

1. Tap **Tools**, then **Edit mixer**. You can also hold an empty place on the mixer.
2. Open **Pages** and tap **New page**.
3. Choose **Row of strips**, **Copy this page**, or a template: **Vocals**, **Drums**, **Band** or **Stream**. Templates pick channels by name. **Build your own** is for a page you put together piece by piece. See [Your own pages](/docs/own-pages).
4. Open **Channels**. Tap a channel to show or hide it, or drag it to its place.
5. Tap **Done**.

In **Pages** you can also rename a page, give it a color, hide it or delete it. **More** has the rest, such as **Copy page** and **Show on every mixer**.

To take pages to another device, tap **More**, then **Copy pages as text**. On the other device, use **Import pages** and paste the text.

If a page has a channel the connected mixer does not have, that channel is left out.

## Edit mixer

**Edit mixer** changes what the mixer screen shows. The mix does not change while you edit. **Undo** and **Redo** step through your changes, **Cancel** drops them and **Done** keeps them.

- **Strips:** choose what a strip shows. **This page** or **Every page** sets where it counts. **Start from** has ready-made strips: **Full**, **Essential**, **Monitor** and **Phone**.
- **Channels:** choose the channels of the page and their order. **Add a space** puts a gap between strips.
- **Pages:** make, order, hide and delete pages. **Channel names**, **Several channels** and **Group members** are here too.
- **Bars:** choose which keys go in the **Toolbar**, in the **Sidebar** or **Not on a bar**. You can also pin channels to every page and add a bar with the meters of all channels.
- **Buttons:** add a button to the page, to the sidebar or to a strip.

To keep a layout under a name, use **Saved layouts** in **Bars**. To save it to a file or go back to an earlier one, use **Settings**, **Mixes & backups**.

## Monitor mixes

Pick a bus and the faders turn into sends to that bus, so you can mix someone's monitors with the same faders.

1. Pick a bus under **Outputs** in the sidebar, or tap **Mix** on the main strip.
2. The top bar now reads **Send to** and the name of the bus. The main strip becomes the master of that bus.
3. To go back to the main mix, pick the main output again.

**Tools**, **Mix tools** has actions for the open mix, such as **Copy mix** and **Presets**. Which ones you get depends on the mixer.

Musicians can control their own mix from a phone. See [Joining with a code](/docs/joining).

Picking a subgroup does not turn the faders into sends.

## Monitor, talkback and oscillator

**Tools**, **Monitor** has the monitor output of the mixer, with its talkback and oscillator. It shows only what the connected mixer has.

- **Hold to talk** is on while you hold it. **Talk key** sets whether a tap keeps it on. It goes off when you leave the page or the app.
- While an oscillator runs, a key in the top bar stops it from any page.

## Mute groups and DCAs

If your mixer has mute groups, tap a group under **Mute** in the sidebar to turn it on or off. Without a sidebar, use **Tools**, **Edit mixer**, **Pages**, **Mute groups**.

To change which channels are in a group, tap **Tools**, **Edit mixer**, **Pages**, **Group members**. You can also do it on the **Input** page of [channel processing](/docs/channel-processing).

DCAs show up as their own strips when the mixer has them.

## Channel names

Tap a channel name to open its settings. Hold it to change the icon. You can choose what tap, double tap and hold do in **Settings**, **Appearance & controls**, under **Touching a channel name**.

## Stereo pairs

Open the channel settings, tap **More**, then tap the key that links the channel with its neighbor, for example **Link 1–2**. The same key unlinks them. A linked pair shows as one strip numbered like `1–2`. Moving its fader moves both channels.

## Phone layout

On a phone there is no sidebar. Pages are in the top bar, the other screens are under **Tools**, and the rest is in **Settings**.

![The mixer on a phone](/screenshots/ipad-2026-11-07/mixer-phone-detail.png)

## Meters

For a bigger view of levels, tap **Tools**, then **Meters**.

![The Meters screen](/screenshots/ipad-2026-11-07/meters-framed.png)

Peak hold time, clip hold and meter refresh rate are in **Settings**, **Appearance & controls**.
