---
title: Getting started
group: Start
order: 1
description: Install OpenFader, connect to your mixer, or try it offline.
---

OpenFader runs on a phone, tablet or computer and controls your mixer over the network. This page covers installing it and connecting for the first time.

## Install

Downloads are on the [GitHub releases page](https://github.com/gladsonsam/OpenFader/releases/latest).

| Platform | File | Notes |
| --- | --- | --- |
| Windows, 64-bit | `OpenFader-<version>-windows-x64-setup.exe` | Installs into your user folder. No admin rights needed. |
| Android | `OpenFader-<version>-android.apk` | For 64-bit ARM devices. Not on the Play Store. Install the APK directly. |
| Linux, 64-bit | `OpenFader-<version>-linux-x64.AppImage` | One file, nothing to install. |

There is no app for iPhone, iPad or Mac yet. They can use the browser page of a computer that runs OpenFader. See [Connect through a computer](#connect-through-a-computer).

To start the AppImage, make it executable in the file properties, or run `chmod +x OpenFader-*.AppImage`. Then open it.

OpenFader looks for a new version once a day. When one is ready, press **Restart to update** in **Settings**, **Help**. Nothing is installed before you press it. On Android it asks before it downloads.

Before you install on Windows:

- Stop a recording that runs. Setup closes OpenFader by itself.
- The installer is not code-signed.
- If you want to record, install your audio interface's ASIO driver. See [Recording](/docs/recording).

## Connect to your mixer

Your device and the mixer must be on the same network. Discovery does not cross subnets, so a guest Wi-Fi or a separate VLAN will not see the mixer.

The app opens on the Connections screen and starts looking for mixers straight away.

![The Connections screen](/screenshots/ipad-2026-11-07/start-connections-framed.png)

1. Tap **Discover** if your mixer is not listed yet. On Android, allow the Nearby devices permission when asked (older Android versions ask for Location).
2. Tap **Connect** next to your mixer.
3. The mixer opens when the connection is ready. If it does not, tap **Open mixer**.

### How are you mixing?

The app asks this the first time you open a mixer. A device that joined a computer is asked once it has access.

- **Front of house** starts with a layout for mixing the room.
- **Monitors** starts with a layout for mixing what the band hears. **Talkback**, **Monitor** and **Mix tools** are in its toolbar where your mixer has them.
- **Broadcast** starts with a layout for a stream or a recording.
- **Musician** opens one mix, with only the controls for that mix. Pick yours from the list.
- **Skip** opens the mixer without choosing.

**Monitors**, **Broadcast** and **Skip** are there only while you have not changed the layout of that mixer.

You can change the layout later. See [Edit mixer](/docs/mixing#edit-mixer).

### Add a mixer by IP address

If your mixer does not show up, add it by its address. The mixer shows its IP address in its own network settings.

1. Tap **Add manually**.
2. Choose the **Type**, or leave it on **Automatic**.
3. Enter the **Address**. A join link works too.
4. Tap **Connect**.

![The Add mixer manually window](/screenshots/ipad-2026-11-07/connect-add-detail.png)

> A Mackie DL32S can take up to 90 seconds to load. **Discover** can also miss a DL32S the first time, so adding it by IP address is the reliable way in.

The **Type** list has **Behringer X-Air**, **Behringer X32**, **Mackie DL32S**, **Behringer WING**, **Allen & Heath Qu**, **Allen & Heath SQ, CQ, Qu-5/6/7**, **Allen & Heath dLive**, **Yamaha**, **PreSonus StudioLive**, **Soundcraft Ui** and **OpenFader computer**. Only X Air and DL32S are tested on real mixers. See [Supported mixers](/docs/mixers).

## Connect through a computer

A computer running OpenFader can share its mixer connection with other devices.

The quickest way is a code: on **Connections**, tap **More**, the three dots, then **Add device**. See [Joining with a code](/docs/joining).

To use an address and a password instead:

1. On the computer, open **Settings**, then **Sharing**.
2. For browsers, switch on **Web browsers**. The address appears below it.
3. For the OpenFader app on other devices, switch on **OpenFader apps**.
4. You can also set a **Password** there.

Then connect from the other device:

- In another OpenFader app, tap **Discover** on **Connections**. Then tap **Connect**, or **Browser** to use the browser. You can also tap **Add manually** and enter the computer's address and app port.
- In a browser, open the address shown on the computer, such as `http://<computer address>:8846`.

The browser loads the same app. If the computer has a password, enter it before connecting. Without a password, open the page by IP address or local network name. A web domain name does not work.

**New devices** in **Sharing** sets whether they start with **View only** or **Full access**. To give a device access, tap **Device waiting** on the computer, choose what it can do and tap **Apply**. On a phone or small tablet **Device waiting** is in **Tools**. The device keeps this access when it connects again.

Keep the computer running and both devices on the same network. If local discovery is unavailable on your device or network, use the displayed address.

### Run it in Docker

The container serves the browser page and lets OpenFader apps connect.

```sh
docker build -t openfader-serve .
docker run --rm -p 8080:8080 -p 8845:8845 -v openfader-data:/data openfader-serve
```

Open `http://localhost:8080` on the host, or use the host's address from another device. The OpenFader app connects to the host on port `8845`. Use **Connections** in the browser to select a mixer the container can reach, or add the `--driver` and `--addr` flags to the run command.

- Every device that connects gets **Full access** at first. Set a password if others use the same network.
- Set `OPENFADER_SERVER_PASSWORD` in the container environment to require a password. It is saved in `/data`; leaving the variable unset on a later run keeps the saved password. Setting it to an empty string removes the saved password.
- To change the browser port, set `PORT=9090` and publish `-p 9090:9090`.
- To change the native app port, set `APP_PORT=9190` and publish `-p 9190:9190`.
- Keep the `/data` volume to preserve takes, scenes and settings.
- To keep new takes on another disk, mount it with `-v /your/disk:/recordings` and set `OPENFADER_RECORDINGS_DIR=/recordings`. The folder must be writable for user 10001. Earlier takes stay in `/data`.
- Mixer discovery broadcasts may need host networking on Linux. Directed connections use the container's route to the mixer.
- Recording uses the container's Linux audio devices. Give it access to the intended device and its host audio group if you want to record; the image cannot create an audio interface.

## Control from other programs

The Windows and Linux apps and the Docker image include `openfader-cli`, for scripts and MCP clients such as an AI assistant. An MCP client asks before a risky change, can undo its own changes, and can be limited to reading. It works with the OpenFader that runs on the same computer. See its [guide](https://github.com/gladsonsam/OpenFader/blob/main/crates/cli/README.md).

For button panels there is a [Companion module](https://github.com/gladsonsam/OpenFader/blob/main/scripts/companion/README.md).

## Next time

Mixers you connect to are saved and listed under **Recent connections** on the start screen. With **Reconnect to the last mixer** turned on, which is the default, the app reconnects at launch.

To skip the Connections screen entirely, go to **Settings**, **Look and controls**, **Startup** and set **Start on** to **Last mixer**.

If the connection drops, the page you were on stays, dimmed and with its last values, and the top bar shows **Reconnecting…**. You cannot change anything on it until the mixer is back. Then you go on where you were. If the bar shows **Mixer disconnected**, tap **Reconnect**.

Tapping **Disconnect** stops the app from reconnecting to that mixer at the next launch.

## Try it without a mixer

Tap **Work offline** at the bottom of the start screen. You get a simulated mixer with moving meters, so you can learn the app or plan a layout before the gig.

Nothing you change there reaches a real mixer.

To connect to a real mixer afterwards, tap **Settings**, then **Connections**.

To set up a show at home and put it on your mixer later, tap **More** on the start screen, then **Prepare a show**. See [Preparing a show](/docs/scenes#preparing-a-show).

## If it cannot find your mixer

- Check the mixer is switched on and on the same network and subnet as your device.
- Check the mixer's IP address has not changed, then add it by address.
- On Android, check that OpenFader has the Nearby devices (or Location) permission.
- "No supported mixer answered. Check the address." means nothing answered there. Check the address and the mixer type.
- "Searching is not allowed" means the app has no permission to look for mixers. Tap **Allow network access**, allow it and tap **Discover** again.
