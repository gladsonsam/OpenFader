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

Otherwise the **Manual playback** window opens and shows the reason. Manual playback works with any suitable audio interface, also without a network mixer. You set up and restore the mixer routing yourself.

## Run an automatic soundcheck

1. In the recorder, tap **Playback**, then the name of the take, and tap **Open** beside a take.
2. Tap **Play**. Pick a playback interface if asked.
3. If **Map tracks to mixer inputs** opens, choose the input for each track and tap **Save mapping and play**. Tracks without an input and inputs without a track are silent. Otherwise OpenFader asks before it replaces the live inputs. Tap **Play take**.
4. Tap **Mixer** at the top left to work on EQ, dynamics and levels.

OpenFader saves your live input patching, switches the inputs to the playback channels and starts the take. Your faders, mutes and processing work as normal.

To finish, tap **Return to live**. On a phone on its side this is the lit **Soundcheck** key. OpenFader puts your input patching back. Your mix changes stay.

**Stop** only stops playback. The mixer stays on the playback channels until you return to live.

## Run a manual soundcheck

1. On the mixer, patch the channels you want to the playback channels of the interface, and turn output levels down to a safe level.
2. In the recorder, open a take and tap **Start** beside **Soundcheck**. On a phone on its side the key is called **Soundcheck**.
3. In **Manual playback**, choose an output for each track. Each output can only be used once.
4. Tap **Play with this mapping**.

OpenFader never changes the mixer in manual mode.

To finish, tap **Return to live**. Playback stops. Switch the mixer back to its live inputs, then tap **Live inputs restored**. Until you do, OpenFader does not start a new recording or soundcheck.

## If something goes wrong

If the mixer disconnects, or someone changes the patching at the desk during an automatic soundcheck, OpenFader does not guess. It shows **Routing recovery required**:

- **Rebind recovery:** use this when the same mixer is connected again. Tap **Confirm mixer and rebind**, then return to live to put the patching back.
- **Keep current routing:** use this if you already put the mixer back by hand.

Recording stays blocked until one of these is done.

## Quitting during a soundcheck

OpenFader asks before quitting. **Stop and quit** stops playback and returns the mixer to its live inputs first. For a manual soundcheck, tap **Stop output**, put the live inputs back on the mixer yourself, then tap **Live routing restored**.
