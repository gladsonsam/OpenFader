---
title: Virtual soundcheck
group: Recording
order: 12
description: Mixing from a recording instead of the band.
---

Virtual soundcheck plays a recorded take back through the mixer's channels, so you can work on the mix without the band. It runs from the [recorder](/docs/recording) on a computer.

You need:

- a complete take, recorded in OpenFader or imported
- an audio interface whose sample rate matches the take
- the mixer's channels fed from the interface's playback outputs, either set up by OpenFader (automatic) or by you (manual)

## Automatic or manual

If OpenFader can switch the inputs of your mixer to the playback channels and back, it does so when you tap **Play**. This is marked "Testing needed" for every mixer. It needs a matching audio interface, and the mixer has to report its routing.

Otherwise you do it by hand in the window **Through the mixer**. This works with any suitable audio interface, also when OpenFader is not connected to the mixer.

## Run an automatic soundcheck

1. In the recorder, tap **Playback**, then the name of the take, and tap **Open** beside a take.
2. Tap **Play**. Pick an audio interface if asked.
3. If **An input for each track** opens, choose the inputs and tap **Play**. Tracks without an input and inputs without a track are silent. Otherwise OpenFader asks before it replaces the live inputs. Tap **Play take**.
4. Tap **Mixer** at the top left to work on EQ, dynamics and levels.

OpenFader saves your live input patching, switches the inputs to the playback channels and starts the take. Your faders, mutes and processing work as normal.

To finish, tap **Return to live**. OpenFader puts your input patching back. Your mix changes stay.

**Stop** only stops playback. The mixer stays on the playback channels until you return to live.

## Run a manual soundcheck

1. On the mixer, patch the channels you want to the playback channels of the interface, and turn output levels down to a safe level.
2. In the recorder, open a take and tap **Soundcheck** at the top. On an upright phone, tap **Start** beside **Soundcheck** at the bottom. If you see neither, **Start soundcheck** is in the menu with the three dots.
3. In **Through the mixer**, choose an output for each track. Each output can only be used once.
4. Tap **Play**.

OpenFader never changes the mixer in manual mode.

To finish, tap **Return to live**. Playback stops. Switch the mixer back to its live inputs, then tap **Live inputs restored**. If you tap **Not yet**, tap **Confirm live inputs** later. Until you do, OpenFader does not start a new recording or soundcheck.

## If something goes wrong

If the mixer disconnects, or someone changes the patching at the desk during an automatic soundcheck, OpenFader does not guess. It shows **Restore live inputs**:

- **Return to live:** use this when the same mixer is connected again. OpenFader asks whether it is the same one, then puts the patching back.
- **Already restored:** use this if you already put the mixer back by hand. OpenFader compares the inputs. If it cannot, for example because that mixer is no longer there, it asks whether to continue without the check. Look at every channel on the mixer first.

Recording stays blocked until one of these is done.

If the recorder computer stops in the middle of a soundcheck, the playback goes silent but the mixer stays on the playback channels. Start OpenFader on that computer again, connect it to the mixer, and open **Recorder**. Only that computer knows how the inputs were.

## Quitting during a soundcheck

OpenFader asks before quitting. **Stop and quit** stops playback and returns the mixer to its live inputs first. For a manual soundcheck, tap **Stop playback**, put the live inputs back on the mixer yourself, then tap **Live inputs restored**.
