---
title: Scenes
group: Mixer
order: 9
description: Saving and recalling scenes, and preparing a show at home.
---

Open **Tools**, then **Scenes**. The page has the scenes of one show. A show is a named set of scenes, stored on this device. Tap its name at the top to open another one.

Everything else is in the menu with the three dots at the top right:

- **Fade** and **Protected channels** set what a recall does.
- **Local snapshots:** numbered saves of the mix, stored on this device.
- **Mixer snapshots:** the scenes stored on the mixer itself, if OpenFader can read them. The entry can be named after your mixer, such as **X AIR snapshots**.
- **Prepared shows**, where your mixer allows it. See [Preparing a show](#preparing-a-show).
- **Open file** opens a scene or preset file.

![The Scenes screen](/screenshots/ipad-2026-11-07/scenes-framed.png)

## Shows

Use a show for one service or one band, for example.

1. Tap **New show**. Type a name for the show, and one for its first scene if you do not want **Scene 1**. Tap **Save**. The current mix is saved as that scene.
2. Change the mix, then tap **Save scene** to add it to the same show.
3. To start another show, tap the name of the show and choose **New show**.

To delete a show, delete its scenes, tap the name of the show and choose **Delete empty show**.

Tap a scene to recall it. The dots beside it have **Selective recall…**, **Move…** and **Delete**. Saving with a name that already exists asks before replacing it.

**Previous** and **Next** recall the scene before or after the last one you recalled, after asking. Each key has the name of its scene, and a check mark shows where you are. To do this from the mixer or from a MIDI control, add **Previous scene** or **Next scene** as a button. A button or MIDI control that recalls asks first. Turn off **Ask first** for that button, or for that control in the MIDI settings, to recall at once.

### Channels a recall leaves alone

Tap **Protected channels** in the menu and choose channels and mixes, such as the pastor's microphone or the stream. Recalls from this show then leave everything on them as it is: level, mute, processing, sends and assignments. The number of protected channels is in the question before the recall.

- A linked pair is protected together.
- What other channels send to a protected mix stays too.
- If a protected channel shares its input with another channel, that input's gain and phantom power stay.
- A DCA or mute group that the recall changes can still change what you hear from a protected channel.
- The output socket that a protected mix goes out of is not protected.
- **Selective recall…** and local snapshots do not use this list.

## Local snapshots

Open **Local snapshots** in the menu. Tap **Save snapshot**, type a name and tap **Save**. The mix goes in the next free number, from 001 to 999. Tap a snapshot to recall it. The dots beside it have **Selective recall…**, **Rename** and **Delete**. **Delete all**, behind the dots at the top, removes every local snapshot, after asking.

### Selective recall

1. Tap the dots beside a scene or snapshot, then **Selective recall…**.
2. Choose the inputs and what comes back for them.
3. Check the list of changes, then recall.

## Fade

**Fade**, in the menu of the page, sets how long the faders take to reach their new places when you recall a whole scene or snapshot, from **At once** to **10 s**. It applies to shows and local snapshots recalled from this device, and is shown only where the mixer supports it. Mutes, sends and everything else change at once. So does a fader that goes down on a channel whose gain or one of whose sends goes up, or whose input changes. A fader that somebody moves meanwhile, in OpenFader or on the mixer, leaves the fade and stays where it was put. **Stop recall** ends it where it is.

## Mixer snapshots

Open **Mixer snapshots** in the menu. What you can do here depends on the mixer. Tap **Show snapshots** to read the list, then tap a snapshot to see its actions, such as **Recall**, **Rename** and **Delete**. Every change asks you first.

- **X Air:** 64 slots. **Recall scope** chooses which parts come back. **Snapshot steps**, in the menu of the page, goes through the named ones in order.
- **DL32S:** the stored show. **Recall Default** resets the mixer. **Save show file** copies the show to this device, and **Open show file** opens one to look at.
- **X32 and M32:** scenes, snippets, cues and presets. **Files** saves the current mix or the routing as an OpenFader file and imports one. These are not the files the desk saves to a USB stick; for those, see [Scene and preset files](#scene-and-preset-files). **Copy** copies a scene or preset to another slot. Before an import, OpenFader keeps the present settings on this device. Tap them under **Files** and choose **Put back** to return to them. A channel or effect preset asks which channel or effect it is for.
- **WING:** the scenes of the open show, as a list only. To recall one, use **Settings**, **This mixer**, **Console controls**.

## Preparing a show

Set up names, levels and processing at home, then put them on your mixer at the venue.

### At home

1. On the start screen, tap **More**, then **Prepare a show**.
2. Choose your mixer. The menu lists the models this works for.
3. If a show for this model exists, tap **Continue**, or **Start over** to delete it and begin again.
4. Set up the mixer as usual.

OpenFader saves the show on this device by itself. There is one for each model.

To begin with the settings of a real mixer, connect to it first. Then open **Tools**, **Scenes**, choose **Prepared shows** in the menu and tap **Save a copy** under **Copy from this mixer**.

### At the mixer

1. Connect to the mixer.
2. Open **Tools**, **Scenes**, then choose **Prepared shows** in the menu.
3. Tap the show. OpenFader compares it with the mixer. Nothing is sent yet.
4. Under **What**, **Channels** and **Effects**, choose what to send. **Names, colors and icons** and **Channel EQ and dynamics** are chosen at first.
5. Tap **Put on mixer** and confirm.

What gets louder is sent last. Faders and mutes work meanwhile and stay as you set them. **Stop** ends it after what is on its way.

- For a show that began as a copy from a mixer, **Send** chooses between **My changes** and **Everything**.
- Phantom power and routing are never sent.
- [Protected channels](#channels-a-recall-leaves-alone) of the open show are left out, unless you choose them under **Protected**.
- **Undo prepared show** in the menu takes it back. What was changed on the mixer since then stays. It is gone after a scene recall or when the mixer disconnects.
- To delete a show, tap the dots beside it, then **Delete**.

## Scene and preset files

**Open file**, in the menu, opens a scene or preset file to look at and edit without a mixer. **Save a copy** writes your changes to a new file.

It opens the `.scn` scene files an X32 or M32 saves to a USB stick. While one is connected, **From mixer** reads the current mix as such a file.

## Before the gig

- A recall changes live levels and routing, also on locked strips. If another device has locked a mix, an effect or a channel with an insert, the recall can stop before it changes anything and say so. Protected channels stay as they are.
- A recall goes on when you switch to another window, or when a device that uses the mixer of another computer loses its connection. **Stop recall** ends it where it is. It also ends at once when you remove that device or limit what it may do, and the other devices say so.
- After a recall, OpenFader reads the levels and mutes back and names the strips that are not where the scene has them. On an X Air, XR or WING it also checks most other settings and sends lost ones again. If one still has another value, it names the channel and the setting. On a WING that can also be one that somebody changed on the console during the recall. It does not check every value. If it says **Partial recall**, it names the channels that are still muted. Check the levels and the routing on the mixer.
- A recall sets the gains, faders and sends that go down first, and the gains and sends that go up last. If it stops half way, a channel is too quiet rather than too loud.
- Channels that a scene opens stay muted until the rest of it is set. If a recall stops before that, they are still muted. A channel that somebody mutes during a recall stays muted, and the others open. If the mixer does not confirm that a channel opened, OpenFader leaves it muted and names it.
- **X Air, XR, X32 and M32:** a fader that somebody moves during a recall stays where they put it. On an X Air or XR, a muted channel whose fader still moves at the end stays muted, and OpenFader names it.
- A send level or gain that somebody moves in OpenFader during a recall stays where they put it.
- **X Air, XR, X32 and M32:** a scene does not change which channels or mixes are linked. If the links differ, the recall stops before it changes anything and names the pairs. Link or unlink them on the mixer, then recall again.
- **X32 and M32:** if a scene has one half of a linked pair open and the other muted, both can end up muted, and OpenFader names the channel.
- **DL32S:** a scene has the inputs, returns, FX returns and VCAs with their sends, the routing and the main fader. It does not have the level, mute and processing of the Aux and subgroup outputs, the main mute and processing, mute groups, or the effects. A recall leaves those as they are.
- Recall safes on the mixer are separate from **Protected channels**. OpenFader does not read them.
- Shows, prepared shows and local snapshots stay on this device. To keep a copy or move them to another device, use **Export backup** in **Settings**, **Files**.
- If the file with your shows is damaged, OpenFader keeps it under another name and goes on with the shows as they were at the last start. A message names the kept file.
- Scenes cannot be used while an access limit is on, because a recall could change controls you locked.
- **Not saved after the app closes.** means the device could not store the library.
