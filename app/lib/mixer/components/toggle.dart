import '../../palette.dart';

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../design.dart';
import '../../ui/controls/console_key.dart';
import '../../ui/controls/console_key_body.dart';
import '../../ui/overlays/console_notice.dart';
import '../../core/haptics.dart';
import '../../design.dart';
import '../../ui/text/console_fit_text.dart';
import 'banks.dart' show mixerSoloAction;

/// Which live state a [MixerToggleCell] binds to. Both kinds share the same
/// readiness gate, touch target and semantic toggle contract.
enum MixerToggleKind { mute, solo }

void showMuteLocked(BuildContext context) => showConsoleNotice(
  context,
  const ConsoleNotice(MixerController.muteLockedReason, icon: Icons.lock),
);

void switchMuteLock(
  BuildContext context,
  MixerController controller,
  MixerChannel ch,
) {
  final lock = !controller.muteLocked(ch);
  hapticTick();
  unawaited(controller.setMuteLocked(ch, lock));
  showConsoleNotice(
    context,
    ConsoleNotice(
      '${ch.name} mute ${lock ? 'locked' : 'unlocked'}',
      icon: lock ? Icons.lock : Icons.lock_open,
    ),
  );
}

/// The mute or solo of a strip from somewhere else than its key. [ready] is
/// what the strip can do now. One that cannot says why.
void toggleStripMute(
  BuildContext context,
  MixerController controller,
  MixerChannel ch,
  int ready,
) {
  if (ready & 2 == 0) {
    _showUnavailable(context, controller, ch, 2, _muteUnavailable(controller, ch));
  } else if (controller.muteLocked(ch)) {
    showMuteLocked(context);
  } else {
    controller.toggleMute(ch);
  }
}

void toggleStripSolo(
  BuildContext context,
  MixerController controller,
  MixerChannel ch,
  int ready,
) => ready & 8 == 0
    ? _showUnavailable(
        context,
        controller,
        ch,
        8,
        controller.store.soloUnavailableReason(
          ch.master ? -1 : ch.channel ?? -1,
        ),
      )
    : mixerSoloAction(context, controller, ch);

String _muteUnavailable(MixerController controller, MixerChannel ch) =>
    controller.store.controlLocked(ch.master ? -1 : ch.channel ?? -1, 'mute')
    ? 'Mute is not open to you'
    : 'Mute unavailable';

/// Until the strip can do what [bit] stands for.
void _showUnavailable(
  BuildContext context,
  MixerController controller,
  MixerChannel ch,
  int bit,
  String? reason,
) {
  final ready = controller.store.controlReadyNote(
    ch.master ? -1 : ch.channel ?? -1,
  );
  showConsoleNotice(
    context,
    ConsoleNotice(
      reason ?? 'Not possible now.',
      icon: Icons.block,
      problem: true,
    ),
    on: ready,
    until: () => ready.value & bit != 0,
  );
}

/// Strip-level mute or solo row. The cell owns the live notifier so a tap
/// rebuilds one strip, not the shell or its siblings.
class MixerToggleCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final MixerToggleKind kind;
  final int ready;
  final bool Function()? personalMixValid;
  final double visualHeight;

  /// The corners it has as a section of the fader panel, or null for a key.
  final BorderRadius? section;
  const MixerToggleCell({
    super.key,
    required this.channel,
    required this.controller,
    required this.kind,
    required this.ready,
    this.personalMixValid,
    required this.visualHeight,
    this.section,
  });

  @override
  Widget build(BuildContext context) {
    final ch = channel;
    final isMaster = ch.master;
    final chIndex = ch.channel;
    final fontSize =
        section != null || visualHeight >= AppDesign.actionLargeHeight
        ? AppDesign.rowLabel
        : AppDesign.body;
    // A tap that lands after a mix or page switch must not act on the new
    // occupant of this slot.
    final layer = controller.stripLayer;
    bool current() =>
        controller.onStripLayer(layer) && personalMixValid?.call() != false;
    switch (kind) {
      case MixerToggleKind.mute:
        final muteNote = controller.muteNoteOf(chIndex, isMaster);
        final groupNote = controller.store.controlGroupNoteOf(
          isMaster ? -1 : chIndex ?? -1,
        );
        final locked = controller.muteLocked(ch);
        // In a mix without its own mute this is the mute of the channel.
        final send =
            !isMaster &&
            chIndex != null &&
            controller.store.sendsOnFaders &&
            controller.store.surfaceMuteOffered(chIndex);
        final channelNote = send
            ? controller.store.channelMuteOf(chIndex)
            : null;
        // A mute is not locked by accident in a mix of one's own. One that is
        // locked can be unlocked there.
        final lockable = locked || personalMixValid == null;
        void lock() {
          if (current()) switchMuteLock(context, controller, ch);
        }

        return ListenableBuilder(
          listenable: Listenable.merge([muteNote, groupNote, channelNote]),
          builder: (context, _) => MixerToggle(
            locked: locked,
            onLock: ready & 2 != 0 && lockable ? lock : null,
            key: ValueKey(layer),
            // A musician has no other mute.
            label: send && personalMixValid == null ? 'Send mute' : 'Mute',
            short: send && personalMixValid == null ? 'Mute' : null,
            initial: 'M',
            unavailableReason: ready & 2 != 0
                ? null
                : _muteUnavailable(controller, ch),
            mutedBy:
                groupNote.value.mutedBy ??
                (channelNote?.value == true
                    ? 'Channel muted'
                    : null),
            visualHeight: visualHeight,
            section: section,
            fontSize: fontSize,
            channelName:
                send && controller.sendsOnFadersBusName != null
                ? '${ch.name} send to ${controller.sendsOnFadersBusName}'
                : ch.name,
            on: ready & 2 != 0 && muteNote.value,
            activeColor: ConsolePalette.of(context).mute,
            activeForeground: ConsolePalette.of(context).onDanger,
            onPressed: ready & 2 != 0
                ? () {
                    if (!current()) return;
                    if (locked) return showMuteLocked(context);
                    controller.toggleMute(ch, guard: current);
                  }
                : null,
          ),
        );
      case MixerToggleKind.solo:
        return ValueListenableBuilder<bool>(
          valueListenable: controller.soloNoteOf(
            isMaster ? -1 : (chIndex ?? -1),
          ),
          builder: (context, solo, _) => MixerToggle(
            key: ValueKey(layer),
            label: 'Solo',
            initial: 'S',
            unavailableReason: ready & 8 != 0
                ? null
                : controller.store.soloUnavailableReason(
                    isMaster ? -1 : chIndex ?? -1,
                  ),
            visualHeight: visualHeight,
            section: section,
            fontSize: fontSize,
            channelName: ch.name,
            // Active monitoring remains visible to observers.
            on: solo,
            activeColor: ConsolePalette.of(context).solo,
            activeForeground: ConsolePalette.of(context).onSolo,
            onPressed: ready & 8 != 0
                ? () {
                    if (current()) mixerSoloAction(context, controller, ch);
                  }
                : null,
          ),
        );
    }
  }
}

/// The word on the key. A [label] with a [short] form shows only at its full
/// size and clear of both edges, so that all strips of a page say the same.
class _ToggleWord extends StatelessWidget {
  final String label;
  final String? short, initial;
  final double size;
  const _ToggleWord(this.label, this.short, this.initial, this.size);

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, room) {
      final style = DefaultTextStyle.of(context).style.copyWith(fontSize: size);
      // The body of the key keeps the first part of the inset.
      const inset = 2 * (AppDesign.spaceSm - AppDesign.spaceXs);
      final whole =
          short == null ||
          consoleTextWidth(context, label, style) <= room.maxWidth - inset;
      return ConsoleFitText(
        [whole ? label : short!, ?initial],
        style: AppDesign.text(size: size),
        leastSize: AppDesign.caption,
      );
    },
  );
}

/// Shared mute/solo control. A minimum 44-point hit target is independent of
/// the strip density, and screen readers receive both name and toggle state.
class MixerToggle extends StatelessWidget {
  final String label, channelName;
  final String? short;
  final String? initial;
  final String? unavailableReason;
  final String? mutedBy;
  final bool on;

  /// Whether taps are kept off, and what holding the key does about it.
  final bool locked;

  final VoidCallback? onLock;
  final Color activeColor, activeForeground;
  final double visualHeight, fontSize;
  final VoidCallback? onPressed;
  final BorderRadius? section;
  const MixerToggle(
      {super.key,
      required this.label,
      this.short,
      this.initial,
      required this.channelName,
      this.unavailableReason,
      this.mutedBy,
      required this.on,
      this.locked = false,
      this.onLock,
      this.visualHeight = AppDesign.touchTarget,
      this.fontSize = AppDesign.sectionTitle,
      this.section,
      required this.activeColor,
      required this.activeForeground,
      required this.onPressed});

  @override
  Widget build(BuildContext context) => Semantics(
      button: true,
      container: true,
      excludeSemantics: true,
      enabled: onPressed != null,
      onTap: onPressed,
      onLongPress: onLock,
      onLongPressHint: onLock == null ? null : locked ? 'Unlock' : 'Lock',
      toggled: on,
      label: [
        mutedBy == null ? '$channelName $label' : '$channelName local mute',
        ?unavailableReason,
        ?mutedBy,
        if (locked) 'locked',
      ].join(', '),
      child: GestureDetector(
          excludeFromSemantics: true,
          onSecondaryTap: onLock,
          child: ConsoleReasonTap(
              reason: onPressed == null ? mutedBy ?? unavailableReason : null,
              child: ConsoleKeyBody(
              onPressed: onPressed,
              onLongPress: onLock,
              flat: section,
              skin: section != null
                  ? _sectionSkin(ConsolePalette.of(context))
                  : on
                  ? RubberKeySkin.filled(
                      ConsolePalette.of(context), activeColor, activeForeground)
                  : onPressed == null
                      ? RubberKeySkin.off(ConsolePalette.of(context))
                          .disabled(ConsolePalette.of(context))
                      : RubberKeySkin.off(ConsolePalette.of(context)),
              height: visualHeight,
              textStyle: mixerType(context, fontSize, weight: FontWeight.w600),
              decorate: (button) =>
                  _mark(ConsolePalette.of(context), button),
              // One letter where the word does not fit.
              child: _besideMarks(
                  context, _ToggleWord(label, short, initial, fontSize))))));

  /// A word as tall as the key would lie under the marks in its corners.
  Widget _besideMarks(BuildContext context, Widget word) {
    if (mutedBy == null && !locked) return word;
    final mark = locked ? AppDesign.spaceMd : AppDesign.spaceSm;
    final depth = section == null
        ? mark / 2
        : AppDesign.spaceXs + (AppDesign.spaceMd + mark) / 2;
    final line =
        MediaQuery.textScalerOf(context).scale(fontSize) * AppDesign.textHeight;
    if ((visualHeight - line) / 2 >= depth) return word;
    return Padding(
      // On both sides, so that the word stays in the middle.
      padding: EdgeInsets.symmetric(horizontal: mark),
      child: word,
    );
  }

  RubberKeySkin _sectionSkin(ConsolePalette p) => RubberKeySkin(
      fill: on
          ? activeColor
          : onPressed == null
          ? p.rowSurface
          : p.sectionKey,
      text: on
          ? activeForeground
          : onPressed == null
          ? p.disabledText
          : p.mutedText);

  /// Marks sit on the upper corners, above the height of the word, so nothing
  /// moves or is covered when one appears.
  Widget _mark(ConsolePalette p, Widget button) {
    if (mutedBy == null && !locked) return button;
    // The key can be lower than the room it takes taps in.
    const lock = AppDesign.spaceMd, dot = AppDesign.spaceSm;
    final side = section == null ? 0.0 : AppDesign.spaceXs;
    final above = section == null
        ? math.max(0.0, (AppDesign.touchTarget - visualHeight) / 2)
        : side + lock / 2;
    return Stack(fit: section == null ? StackFit.loose : StackFit.expand, children: [
        button,
        if (locked)
          Positioned(
              top: math.max(0, above - lock / 2),
              left: side,
              child: IgnorePointer(
                  child: const MixerLockMark())),
        if (mutedBy != null)
          Positioned(
              top: math.max(0, above - dot / 2),
              right: side,
              child: IgnorePointer(
                  child: DecoratedBox(
                      decoration: BoxDecoration(
                          color: on ? activeForeground : activeColor,
                          shape: BoxShape.circle),
                      child: const SizedBox.square(dimension: dot)))),
      ]);
  }
}

/// The small lock on a mute that was locked by hand.
class MixerLockMark extends StatelessWidget {
  const MixerLockMark({super.key});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(color: p.text, shape: BoxShape.circle),
      child: SizedBox.square(
        dimension: AppDesign.spaceMd,
        child: Icon(Icons.lock, size: AppDesign.spaceSm, color: p.background),
      ),
    );
  }
}
