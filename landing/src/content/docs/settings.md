---
title: Settings
group: App
order: 13
description: App settings and access limits.
---

Tap **Tools**, then **Settings**. On a tablet or computer the gear in the top bar opens it too, and the pages are listed down the left. On a phone, tap a row to open its page. **Search settings** finds a setting by name.

![Settings on a tablet](/screenshots/ipad-2026-11-07/settings-framed.png)

**Connections** opens the list of mixers. **MIDI** is there where the device supports it. **More**, the three dots next to the search, has **Quit OpenFader** on a computer, and **Disconnect computer** or **Sign out** while you use the mixer of another computer.

## This mixer

What the connected mixer itself can set, such as the sample rate, USB audio channels and muting outputs at power-on. Some mixers can also use **DCAs as mute groups** here, or switch all channels with **Auto alternate source** to their **Alternate inputs** at once. **Name** renames the mixer and **Network settings** changes its network address, where the mixer allows it. What appears here depends on the mixer, and the page is in the list once a mixer is open. **Access limits** and, where the mixer has them, **Console controls** are here too.

Changes to the settings of the mixer affect the mixer itself. Mute the main output before you change the sample rate.

## Access limits

Access limits stop this device from changing certain controls. Use them to hand a phone or tablet to a volunteer without risking the whole mix. They are in **This mixer**.

![Access limits](/screenshots/ipad-2026-11-07/settings-access-framed.png)

1. Turn on the limits you want, for example **Input routing**, **Mic preamps**, **Channel mute** or **Pan**. **Restrict all** in **More** turns them all on.
2. Tap **Set passcode**, type a passcode of four characters twice and tap **Set passcode and lock**. Once a passcode exists, the same key reads **Lock**.

While locked, the limits cannot be changed until someone taps **Unlock** and enters the passcode. After five wrong passcodes, each further try waits 30 seconds. **Edit mixer** is not available while locked. To change or remove the passcode, unlock first and use **More**.

Things to know:

- Limits only apply to this device. They do not lock the mixer, and other devices or the mixer's own controls can still change everything.
- Limits are not mix isolation. Channel faders and group controls can still affect an output you limited.
- While any limit is on, scene recalls and library changes are blocked on this device.
- The list has only what the connected mixer has. A limit that is on stays in the list until you turn it off.
- **If you forget the passcode, the only way to reset it is to uninstall and reinstall the app.** That can delete local mixes, presets and settings, so export a backup first. **Reset preferences** and **Reset all app data** do not unlock it.

## Mixer page

- **Edit mixer** changes the layout itself. See [Edit mixer](/docs/mixing#edit-mixer).
- **Layouts:** keep several by name, for example one per person or venue. Tap one to **Use**, **Rename** or **Delete** it.
- **Starting layouts:** begin again from **Front of house**, **Monitors** or **Broadcast**.
- **Layout file:** **Save to a file**, **Share** and **Open a file** take a layout to another device. On another mixer model, channels, mixes and effects are matched by name first, then by number. You see how many match and what is left out before the layout opens.
- **Earlier:** **Go back to previous layout** and **Earlier layouts** undo a change you do not like.

## Look and controls

- **Appearance:** Dark or Light. Dark is the default. **High contrast** makes text and lines stronger in both. **Accent color** is **Lime**, **Ocean**, **Violet** or **Your own**.
- **Interface size:** Compact, Comfortable, Large, Larger or Largest. Comfortable is the default. Sizes that would look the same on a device with large text are left out.
- **Keep screen awake:** stop the device sleeping while a mixer is open. A window that is minimised or hidden in the tray does so only while the mixer is connected. On by default.
- **Meters:** **Refresh rate** (30 or 60 fps, 30 is the default), **Peak hold** (1, 3 or 5 seconds) and **Hold clip indicators**. A lower rate saves battery.
- **Faders and selecting:**
  - **Larger fader touch targets** makes fader caps and keys easier to hit. On by default.
  - **Select on fader touch**, **Follow last solo** and **Same channel on devices** choose what selects a channel.
  - **Exclusive solo**, on mixers that support it: a new solo turns the last one off.
- **Touching a channel name:** what tap, double tap and hold do.
- **Startup**, not in a browser:
  - **Start on:** open on the **Connections** screen or straight on the **Last mixer**.
  - **Find mixers automatically:** scan for mixers when the start screen opens.
  - **Reconnect to the last mixer:** reconnect at launch.
  - On a computer, **Close to tray** keeps OpenFader running when you close the window. On Windows, **Start in tray at sign-in** starts it when you sign in.

## Files

In a browser there is no **Backup** and there are no **Local mixes**.

**Export backup** saves local mixes, shows, prepared shows, local snapshots, layouts and presets to one file. Open the mixer first to include its layouts. The file has no passcodes, join codes or network addresses in it.

**Import backup** shows what is in the file. Choose what to add. Nothing is replaced: if a name is already in use, the added one gets a number. Layouts are added under **Layouts**. There is one prepared show for each mixer model: if you have another one already, choose which to keep.

**Local mixes** are mix files stored on this device. Add one with **Import mix**. Tap a mix to **Export** or **Delete** it. **Open offline mixer** opens a mixer with no connection. Nothing there sends anything to the mixer. **Back up automatically**, under **Backup**, keeps a copy of them on this device as you work.

**Saved mixers** lists the mixers on this device. Tap the forget button on one to remove it.

**App data** has what frees space or starts again:

- **Clear cache**, on a phone or tablet, removes temporary files.
- **Reset preferences** puts display, control, meter and connection settings back to their defaults. Layouts stay.
- **Delete layouts** removes every layout of every mixer, with its pages, bars and strips. **Go back to previous layout** in **Mixer page** takes it back.
- **Forget saved mixers** removes every saved mixer from this device.
- **Delete local mixes** removes local mixes and their backups. Export a backup first to keep them.
- **Reset all app data** removes scenes, shows, local mixes, presets, saved mixers, layouts and preferences. This cannot be undone. Access limits stay, so unlock them first.

None of these change anything on the mixer.

## Help

- **Connection help** has quick fixes for a mixer that does not appear or will not reconnect.
- **Keyboard** lists the keys you can use on a computer.
- **Report a bug** and **Request a feature** open the project's issue pages.
- **Diagnostics** shows the connection and checks your mixer.
- **Export diagnostics** creates a file with the versions of the app, the engine and your system, app settings, counts and the last errors since the app started, to attach to a bug report. It contains no mixer addresses and no mix contents.
- **About OpenFader** has **Source code** and **Contributors**, which open the project pages, and **Licences & credits**, which lists the software in OpenFader and its licences.
