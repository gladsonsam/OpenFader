---
title: Routing
group: Mixer
order: 8
description: Patching inputs and outputs.
---

Routing is where you choose which source feeds each channel and output. Open it with **Tools**, then **Routing**.

![The routing grid with channels patched one to one](/screenshots/ipad-2026-11-07/routing-framed.png)

The bar at the top chooses what you patch, such as inputs, outputs or USB sends. Where there is little room, it shows only the chosen one. Tap it to open the list. What you can choose depends on your mixer.

On a tablet or computer, destinations run down the left and sources across the top. The lit cell with a tick is the current patch. On a phone, each row shows a destination and its source. For some choices in the bar, each destination has a few keys instead. Tap a key, then **Apply**.

## Change a patch

1. Tap the cell where the destination and the new source meet. On a phone, tap a destination in the list, then tap the new source.
2. A small window shows the current source and the new one.
3. Tap **Apply**, or **Cancel**.

## Patch many at once

On a tablet or computer, hold and drag across a run of cells. A window lists every change. Tap **Apply** to send them.

**Patch all**, in the menu with the three dots beside the bar, fills in a whole run for you:

- **1:1** patches the first source of the first group to the first destination, the second to the second, and so on.
- **Reverse 1:1** does the same in reverse order.
- **1:1 from selected point** starts from the cell you last picked. It asks where to end.

Where destinations have keys, **Patch all** sets them all to the same choice.

A window lists the changes before anything is sent. They are sent one by one, and **Stop** ends the run. The ones already sent stay.

## Remove a patch

Tap the destination, then **Unpatch**, and confirm. **Unpatch** only appears where the mixer allows a destination to have no source.

## Output settings

Some outputs have extra settings, such as **Tap position**, **Invert** or **Delay time**. Tap the destination to find them. Tap one and pick a value. Which settings appear depends on the mixer and the output.

## When routing is not available

| You see | It means |
| --- | --- |
| **No routing for this mixer** | Your mixer has no routing OpenFader can control. |
| **Not available** | The mixer gives a reason under it. |
| **Not now. Check locks and access limits.** | The destination is locked, limited by an access limit, or not confirmed by the mixer yet. |
| **Routing changed. Select again.** | Someone changed the patch while the window was open. |
| **Mixer disconnected** | Reconnect, then try again. |

Access limits for **Input routing** and **Output patching** can block changes on this device. See [Settings](/docs/settings).
