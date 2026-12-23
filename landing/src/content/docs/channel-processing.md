---
title: Channel processing
group: Mixer
order: 6
description: Gain, gate, compressor and EQ.
---

Each channel has its own processing screen. To open it, tap the gain and EQ preview at the top of a channel strip.

The screen has up to four pages: **Input**, **Gate**, **Comp** and **EQ**. On a tablet or computer they are listed down the left side. On a phone they are tabs along the bottom. Each one shows **On** or **Off** under its name.

A page only appears if your mixer has that processing for this kind of channel. A bus often has no gate, for example, so it has no **Gate** page.

## Moving around

- Tap a page name to switch to it.
- Swipe left or right to go to the next or previous channel.
- Swipe up or down from the top or bottom edge to go to the next or previous page.
- Tap the value in the top bar to type an exact number for the control you last touched.
- Tap **Mixer** in the top-left corner to go back.

## Input

![The Input page](/screenshots/ipad-2026-11-07/channel-input-framed.png)

- **Gain** sets the preamp gain. The bar under it is the level of the input.
- **Trim** adjusts the level after the preamp. **Polarity** flips the signal.
- **48V** turns phantom power on or off. The app always asks you to confirm first. It is not there for an input without it.
- **Keep level** changes the gain and moves the levels after it the other way, so the mixes stay as loud as they were. It asks you to check first.
- **Delay** and **Insert** appear when your mixer has them.

**Source** shows which input feeds the channel. Tap it to choose another one where the mixer allows it, or use [Routing](/docs/routing).

### Sends

The right-hand column lists this channel's sends, one row per bus, matrix or effect, using the names from your mixer. Each row has a level slider and an **M** button to mute that send. Depending on the mixer, you can also set where the send is taken from, either **Pre-fader** / **Post-fader** or a list of tap points.

### Groups

Under **Groups** are buttons that assign the channel to the main mix, subgroups, DCAs (or VCAs), mute groups and views. Only the groups your mixer has are shown.

On mixers with automix, **Automix** has a group of its own here.

## Gate

![The Gate page](/screenshots/ipad-2026-11-07/channel-gate-framed.png)

Tap the **Gate** header to turn the gate on. Set it with **Threshold**, **Range**, **Attack**, **Hold** and **Release**, or drag the handle on the graph. The **IN**, **GR** and **OUT** meters show what the gate is doing.

**Advanced** holds the key source and key filter, if your mixer has them.

## Compressor

![The Compressor page](/screenshots/ipad-2026-11-07/channel-compressor-framed.png)

Tap the **Compressor** header to turn it on. Set it with **Threshold**, **Ratio**, **Attack**, **Gain** (make-up gain) and **Release**, or drag the handles on the graph. **Soft Knee** and **Hard Knee** set the knee. Some mixers offer a **Knee** list instead.

## EQ

![The EQ page](/screenshots/ipad-2026-11-07/channel-processing-framed.png)

Tap the **EQ** header to turn the EQ on.

- Drag a numbered point on the graph to change that band's frequency and gain, or use each band's **G** (gain), **F** (frequency) and **Q** (width) sliders.
- **Shelf** and **Bell** set the band's shape. Some mixers offer more shapes in a **Shape** list.
- **Low cut** takes out the lowest sounds. **Low cut frequency** sets where it cuts, and **Low cut slope** sets how steeply, if your mixer offers it.
- **Analyzer** opens its settings: **Range**, **Peak hold**, **Source**, and **Spectrum** or **Spectrograph** behind the curve.

The number of bands comes from your mixer. Most input channels have four.

## Presets

Every page has a **Presets** button. Presets are saved on this device, not on the mixer.

- **Save current** saves the page's current settings.
- **Recall** loads a preset. It does not change whether the processor is on or off.
- **Copy processor** and **Paste processor** copy settings from one channel to another.

## Name, color and icon

Tap the channel name in the top bar, or tap the name on a mixer strip.

- Type a new name and tap **Rename**.
- **Color** and **Icon** offer what your mixer supports. Pick one and tap **Apply**.
- **Lock mute** keeps the **Mute** key from being tapped by accident.
- **More** holds the stereo link, **Presets** for the whole channel, and **Copy processing** and **Paste processing**.

If the mixer refuses a change, the reason appears in the dialog.

## On a phone

![Channel processing on a phone](/screenshots/ipad-2026-11-07/channel-phone-detail.png)

The pages move to tabs along the bottom, and the channel's fader stays on the right.

## Output processing

Tap the processing preview on the main strip to open **Output processing**. Pick an output from the **Output** list, then choose **EQ**, **Parametric**, **Graphic EQ**, **Comp**, **Delay** or **Output**. Only the ones your mixer has for that output are shown.

On a **Graphic EQ**, **Draw** lets you sketch a curve and **Flat draft** sets every band of the sketch to zero. The mixer changes when you tap **Apply**.

## What the messages mean

| You see | It means |
| --- | --- |
| **Gain unavailable for this source** | The mixer has no gain range for the current input. |
| **Not available now** | The mixer has not sent this value yet, or an access limit is on. See [Settings](/docs/settings#access-limits). |
| **(unconfirmed)** | The mixer did not report the change back. |
