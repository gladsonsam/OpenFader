---
title: Joining with a code
group: Start
order: 3
description: Let a phone or tablet join, and choose what it can see and change.
---

A computer running OpenFader can let other devices control its mixer. They join by scanning a code. There is no password to type.

## Add device

1. On the computer, open **Connections**, tap **More** and choose **Add device**. **More** is the three dots. During a show, **Connections** is in **Settings**.
2. Under **Opens in**, choose **App** if the device has OpenFader, or **Browser** if it does not.
3. If you see **Allow other devices** or **Start web access**, tap it.
4. Under **Access**, choose what the device can do:
   - **View only** sees the mix and changes nothing.
   - **Musician** controls its own monitor mix.
   - **Full access** controls the whole mixer. This is for the app only.
5. Scan the code with the camera of the phone or tablet.
6. Enter your name on the phone or tablet and tap **Join**.

Both devices must be on the same network. If Windows asks whether OpenFader may use the network, allow it, or no other device can join. Each code works once and for two minutes. The computer then shows a new one, so you can add the next person right away.

If the camera cannot open the code, tap the copy button and send the link. In the app, open **Connections**, tap **Add manually** and paste the link as the **Address**.

> Give a full access code only to someone you trust. They can change the whole mixer, scenes and recordings.

## Choose which channels a musician sees

1. In **Add device**, choose **Musician**.
2. Choose the mix. It is the one the musician controls. With **Every mix** they choose it themselves.
3. Tap the microphone key with the number. When the mixer is open, you choose the channels on their strips.
4. Tap the strips the musician needs. **All** and **None** choose them together. Tap **Done**.

The musician gets only these channels and no others.

## Your own mix

This is what a musician sees after joining. With more than one mix, choose yours first.

- The faders set how loud each channel is in your mix only. **Hold the cap, then drag** for fine steps.
- The strip that stays at the side is the level of your whole mix.
- **Muted** on a channel means that it is muted on the mixer or by a group. You can still move its fader.
- To hide channels you do not need, tap **Choose channels** in the bar, then tap a channel. Tap it again to show it.
- To choose another mix, tap the arrow in the top-left corner. With one mix there is a door instead. The app asks first, because leaving disconnects the device.

On a phone on its side the bar is beside the faders, so they are longer.

Your own channel is called **Me** and stays first. OpenFader finds it by the name of the mix or the name you joined with. After you move a fader, it stays the same channel, even if someone renames it. To set it yourself, tap **Choose channels** and pick a channel next to **Me**.

## Change or remove a device

In **Add device**, tap **Joined devices**.

Each device shows what it can do, and whether it is connected or when it was last here.

- Tap a device to change what it can do. **Channels** and **Sends** choose what a musician can use.
- **Move main-mix faders**, under **Main mix**, lets a musician move the chosen channels in the main mix too, up to -10 dB. This also covers page buttons that set levels, and groups. With a mix of their own, a musician cannot mute channels or change their settings.
- Tap the bin next to it to remove it. It disconnects right away and loses its access. To come back, it joins with a new code, or connects again and waits until you give it access.

A device that has joined before gets the same rights when it comes back, also after the computer has restarted. It does not need another code.

If the network gives the computer a new address, the OpenFader app finds it again by itself after a moment. Both must be on the same network. A page in a browser does not: open it at the new address.

A device that signed in with a password, or without any code, stays signed in for a day after it was last here, also when the computer restarts OpenFader. If a page in the browser shows **Signed out**, tap **Sign in**.

While a device uses the mixer through the computer, the computer does not go to sleep by itself. Closing the lid of a laptop can still end the connection. If you quit OpenFader on the computer while other devices are connected, it asks first.

If a new password is set on the computer, every device has to join again.

If a musician's device has locked a channel, a device with full access can tap **Take over lock**.
