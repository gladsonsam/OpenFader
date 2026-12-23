---
title: Routing
group: Mixer
order: 8
description: Patching inputs and outputs.
---

Routing is where you choose which source feeds each channel and output. Open it with **Tools**, then **Routing**.

![The routing grid with channels patched one to one](/screenshots/ipad-2026-11-07/routing-framed.png)

Keys along the top split the routing into areas, such as inputs, outputs and USB sends. Which keys you get depends on your mixer. In each area, destinations run down the left and sources across the top. The lit cell with a tick is the current patch.

## Change a patch

1. Tap the cell where the destination and the new source meet. On a phone, tap a destination in the list, then tap the new source.
2. A small window shows the current source and the new one.
3. Tap **Apply**, or **Cancel**.

## Patch many at once

Hold and drag across a run of cells. A window lists every change. Tap **Apply** to send them.

**Patch all** fills in a whole run for you:

- **1:1** patches the first source to the first destination, the second to the second, and so on.
- **Reverse 1:1** does the same in reverse order.
- **1:1 from selected point** starts from the cell you last picked.

The changes are sent one by one, and **Stop** ends the run. The ones already sent stay.

## Remove a patch

Select the destination, tap **Unpatch**, then confirm. **Unpatch** only appears where the mixer allows a destination to have no source.

## Output settings

Some outputs have extra settings under the destination, such as **Tap position**, **Invert** or **Delay**. Tap one and pick a value. Which settings appear depends on the mixer and the output.

## When routing is not available

| You see | It means |
| --- | --- |
| **Routing controls are unavailable for this driver.** | Your mixer has no routing OpenFader can control. |
| **This destination is unavailable or protected.** | The destination is locked, limited by an access limit, or not confirmed by the mixer yet. |
| **Routing changed. Select again.** | Someone changed the patch while the window was open. |
| **Mixer disconnected** | Reconnect, then try again. |

Access limits for **Input routing** and **Output patching** can block changes on this device. See [Settings](/docs/settings).
