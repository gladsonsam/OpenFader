---
title: MIDI control surfaces
group: Mixer
order: 10
description: Use the faders, knobs and keys of a MIDI device.
---

Connect a MIDI control surface to move levels, mute, solo, select channels and press buttons. This works in the Windows and Linux apps.

## Set it up

1. Connect the MIDI device.
2. Tap **Settings**, then **MIDI**.
3. Choose the device next to **Input**. If it is not in the list, tap **Look for devices**, the key with the round arrow.
   On Linux, **Virtual port** lets another program on the computer connect to OpenFader.
4. If the device has lights or motor faders, choose it next to **Lights** too.
5. For motor faders, turn on **Motor faders**.

## Teach it your controls

1. Under **What it controls**, choose:
   - **On screen** follows the strips you see. The first fader moves the first strip on every page.
   - **Channels** always moves the same channel, on any page. [Group faders](/docs/own-pages#group-faders) of the open page are here too.
   - **Buttons** has mute groups, pages, effects, the recorder and other actions. Under **Levels**, a key sets a fader to the level it has now.
2. For **On screen** and **Channels**, choose **Fader**, **Mute**, **Solo** or **Select**.
3. Tap a name. It shows **Move it now**.
4. Move the fader or press the key on your device.

OpenFader then waits for the next name that has no control yet, so you can move the faders one after another. Tap **Done** when you are finished.

To take a control away, tap its name, then tap **Clear**.

A button for a scene or snapshot asks before it recalls. To recall at once, turn off **Ask first** while it waits for the key.

## When a fader does not match

If a fader on the device is not where the level is, moving it does nothing at first. This keeps the level from jumping. The top bar shows which way to move. When the fader reaches the level, it takes over.

While the faders on the screen set the [gain](/docs/mixing#gain-on-the-faders), controls that follow the screen do not move levels, except for the main strip.

In a musician's own mix, the device only moves levels. Its keys do nothing there.

If the device is unplugged, plug it in again. It works again within a few seconds. The faders then have to reach their levels first, as above.

To stop using the device for now, turn off **MIDI** at the top. Your controls are kept.
