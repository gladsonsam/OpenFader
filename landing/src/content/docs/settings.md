---
title: Settings
group: App
order: 13
description: App settings and access limits.
---

Tap **Tools**, then **Settings**. On a tablet or computer the gear in the top bar opens it too, and the sections are listed down the left. On a phone, tap a section to open it. **Search settings** finds a setting by name.

![Settings on a tablet](/screenshots/ipad-2026-11-07/settings-framed.png)

**Connections**, **Edit mixer** and **Diagnostics** open from here too, and **MIDI** where the device supports it.

## Startup & saved mixers

- **Find mixers automatically:** scan for mixers when the Connections screen opens.
- **Reconnect to the last mixer:** reconnect at launch.
- **Start on:** open on the **Connections** screen or straight on the **Last mixer**.

**Saved mixers** lists the mixers on this device. Tap the forget button on one to remove it.

## Layouts

The layouts are in **Mixes & layouts**. The keys there save and bring back whole layouts.

- **Setups:** keep several layouts by name, for example one per person or venue.
- **Save to a file**, **Share** and **Open a file:** take a layout to another device.
- **Starting layouts:** begin again from **Front of house**, **Monitors** or **Broadcast**.
- **Go back to previous layout** and **Earlier layouts:** undo a change you do not like.

To change the layout itself, see [Edit mixer](/docs/mixing#edit-mixer).

## Mixer setup

Settings that live on the connected mixer, such as clock rate, USB audio channels and power-on safe levels. What appears here depends on the mixer. It is empty until you are connected.

Changes here affect the mixer itself. Mute the main output before you change the sample rate.

## Mixes & layouts

Local mixes are mix files stored on this device. Add one with **Import mix**, and use the export button on a mix to share it. Nothing in this section sends anything to the mixer.

Turn on **Back up changes automatically** to keep a copy of your local mixes on this device as you work.

## Backup

**Export backup** saves local mixes, shows, prepared shows, local snapshots, layouts and presets to one file. Open the mixer first to include its layouts. The file has no passcodes, join codes or network addresses in it.

**Import backup** shows what is in the file. Choose what to add. Nothing is replaced: if a name is already in use, the added one gets a number. Layouts are added under **Setups**. There is one prepared show for each mixer model: if you have another one already, choose which to keep.

## Access limits

Access limits stop this device from changing certain controls. Use them to hand a phone or tablet to a volunteer without risking the whole mix.

![Access limits](/screenshots/ipad-2026-11-07/settings-access-framed.png)

1. Turn on the limits you want under **Restrict controls**, for example **Input routing**, **Mic preamps**, **Channel mute** or **Pan**. **Restrict all** turns them all on.
2. Tap **Lock**, type a passcode of four characters twice and tap **Set passcode and lock**.

While locked, the limits cannot be changed until someone taps **Unlock** and enters the passcode. After five wrong passcodes, each further try waits 30 seconds. **Edit mixer** is not available while locked.

Things to know:

- Limits only apply to this device. They do not lock the mixer, and other devices or the mixer's own controls can still change everything.
- Limits are not mix isolation. Channel faders and group controls can still affect an output you limited.
- While any limit is on, scene recalls and library changes are blocked on this device.
- A limit that shows **Not currently available** is for a control the connected mixer does not have.
- **If you forget the passcode, the only way to reset it is to uninstall and reinstall the app.** That can delete local mixes, presets and settings, so export a backup first. **Reset preferences** and **Reset all app data** do not unlock it.

## App data

- **Clear cache** removes temporary files.
- **Forget saved mixers** removes saved mixer names and addresses.
- **Reset preferences** puts display, meter and connection settings back to their defaults. Pages and layouts stay.
- **Delete layouts** removes every page, setup and saved layout for every mixer. **Go back to previous layout** in **Mixes & layouts** takes it back.
- **Delete local mixes** removes the mix files and their backups.
- **Reset all app data** removes local mixes, scenes, shows, presets and preferences. Access limits stay, so unlock them first.

None of these change anything on the mixer.

## Appearance & controls

- **Appearance:** Dark or Light. Dark is the default. **High contrast** makes text and lines stronger in both.
- **Accent color:** **Lime**, **Ocean**, **Violet** or **Your own color**.
- **Interface size:** Comfortable, Compact, Large, Larger or Largest.
- **Keep screen awake:** stop the device sleeping while OpenFader is open. On by default.
- **Meters:** **Refresh rate**, **Peak hold** and **Hold clip indicators**.
- **Touching a channel name:** what tap, double tap and hold do.
- **Larger fader touch targets:** makes fader caps and keys easier to hit. On by default.
- **Select on fader touch**, **Follow last solo** and **Same channel on devices:** choose what selects a channel.
- **Exclusive solo:** a new solo turns the last one off.

On a computer, **Close to tray** keeps OpenFader running when you close the window, and **Start at sign-in in the tray** starts it with the computer.

## About & Support

- **Keyboard** lists the keys you can use on a computer.
- **Report a bug** and **Request a feature** open the project's issue pages.
- **Export diagnostics** creates a file with app settings and counts to attach to a bug report. It contains no mixer addresses and no mix contents.
- **Connection help** has quick fixes for a mixer that does not appear or will not reconnect.
