---
title: Channel processing
group: Mixer
order: 6
description: Gain, gate, compressor and EQ.
---

Each channel has its own processing screen. To open it, tap the gain and EQ preview at the top of a channel strip.

The screen has up to four pages: **Input**, **Gate**, **Comp** and **EQ**. On a tablet or computer they are listed down the left side. On a phone they are tabs along the bottom. **Gate**, **Comp** and **EQ** show **On** or **Off** under their names.

A page only appears if your mixer has that processing for this kind of channel. A bus often has no gate, for example, so it has no **Gate** page.

## Moving around

- Tap a page name to switch to it.
- Swipe left or right to go to the next or previous channel.
- Swipe up at the end of a page to go to the next page, or down at its start to go to the previous one.
- Tap the value in the top bar to type an exact number for the control you last touched.
- Tap the OpenFader logo in the top-left corner to go back to the mixer.

## Input

![The Input page](/screenshots/ipad-2026-11-07/channel-input-framed.png)

- **Gain** sets the preamp gain. The bar under it is the level of the input.
- **Trim** adjusts the level after the preamp. **Ø** flips the polarity of the signal.
- **48V** turns phantom power on or off. The app always asks you to confirm first. It is not there for an input without it.
- **Keep level**, in the **More** menu of the page, changes the gain and moves the levels after it the other way, so the mixes stay as loud as they were. It asks you to check first.
- **Delay** and **Insert** appear when your mixer has them.

**Source** shows which input feeds the channel. Tap the name beside it to choose another one where the mixer allows it, or use [Routing](/docs/routing). If that opens more settings, choose **Input** there.

### Sends

**Sends** lists this channel's sends, one row per bus, matrix or effect, using the names from your mixer. Each row has a level slider and an **M** button to mute that send. Depending on the mixer, **More**, then **Send points**, sets where a send is taken from, either **Pre-fader** / **Post-fader** or a list of tap points.

### Groups

Under **Groups** are buttons that assign the channel to the main mix, subgroups, DCAs (or VCAs) and mute groups. Only the groups your mixer has are shown.

On mixers with automix, tap **Automix** on this page. On a WING, first set **Post use** under **Inserts** to **Automix X** or **Automix Y**. **Weight** then sets how much of the gain the channel gets. The weight has no effect while the group is off, and the page says so. You can turn the group on there or in **Settings**, **This mixer**.

## Gate

![The Gate page](/screenshots/ipad-2026-11-07/channel-gate-framed.png)

Tap the name at the top to turn the gate on or off. Set it with **Threshold**, **Range**, **Attack**, **Hold** and **Release**, or drag the handle on the graph. The **IN**, **GR** and **OUT** meters show what the gate is doing.

**Advanced** holds the key source and key filter, if your mixer has them.

## Compressor

![The Compressor page](/screenshots/ipad-2026-11-07/channel-compressor-framed.png)

Tap the name at the top to turn it on or off. Set it with **Threshold**, **Ratio**, **Attack**, **Gain** (make-up gain) and **Release**, or drag the handles on the graph. **Knee** sets how gradually it starts to work, if your mixer offers it.

## EQ

![The EQ page](/screenshots/ipad-2026-11-07/channel-processing-framed.png)

Tap the name at the top to turn the EQ on or off.

- Drag a numbered point on the graph to change that band's frequency and gain, or use the **Frequency**, **Gain** and **Width** sliders of the band.
- The key beside the name of a band sets its shape, for example **Bell** or **Low shelf**. The shapes come from your mixer.
- **Low cut** takes out the lowest sounds. **Frequency** sets where it cuts, and **Low cut slope** sets how steeply, if your mixer offers it. Some mixers also have **High cut**.
- The analyzer key at the top shows **Spectrum** or **Spectrograph** behind the curve, or turns it **Off**. It also has **Source** and **Settings**, where your mixer offers them.

The number of bands comes from your mixer. Most input channels have four.

## Presets

**Gate**, **Comp** and **EQ** have **Presets** in the **More** menu at the top. Presets are saved on this device, not on the mixer.

- **Save current** saves the page's current settings.
- **Recall** loads a preset. It does not change whether the processor is on or off.
- **Copy processor** and **Paste processor** copy settings from one channel to another.

On an X32 or M32, a preset or a paste on a linked pair sets both channels. The review names them.

On a WING, this works while the standard EQ, gate or compressor is loaded. Copying a whole channel leaves out a processor with another model and says so.

## Name, color and icon

Tap the name on a mixer strip.

- Type a new name and tap the check mark.
- **Color** and **Icon** change as soon as you pick one. The colors come from your mixer.
- **Assign** puts the channel in the DCAs, mute groups and outputs your mixer has.
- **Lock mute** keeps the **Mute** key from being tapped by accident.
- **More** has the stereo link, **Channel presets**, **All channel names**, **Copy processing** and **Paste processing**.

If the mixer refuses a change, the app shows the reason.

## On a phone

![Channel processing on a phone](/screenshots/ipad-2026-11-07/channel-phone-detail.png)

The pages move to tabs along the bottom, and the channel's fader stays on the right.

## Output processing

Tap the processing preview on the main strip to open **Output processing**. Pick an output from the **Output** list, then choose **EQ**, **Parametric**, **Graphic EQ**, **Comp**, **Delay** or **Output**. Only the ones your mixer has for that output are shown. Where an output has more than one kind of EQ, **EQ type** in the **More** menu chooses it. On some mixers the main strip opens the same pages as a channel.

On a **Graphic EQ**, **Draw** in the **More** menu opens a sketch of the curve. **Flat draft** sets every band of the sketch to zero. The mixer changes when you tap **Apply**.

## What the messages mean

| You see | It means |
| --- | --- |
| **Not available now** | The mixer has not sent this value yet, or an access limit is on. See [Settings](/docs/settings#access-limits). |
| **(unconfirmed)** | The mixer did not report the change back. |
