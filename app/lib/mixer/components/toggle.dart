import '../../palette.dart';

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../design.dart';
import '../../ui/motion.dart';
import '../../ui/controls/console_key.dart';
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
    _showUnavailable(context, _muteUnavailable(controller, ch));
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
        controller.store.soloUnavailableReason(
          ch.master ? -1 : ch.channel ?? -1,
        ),
      )
    : mixerSoloAction(context, controller, ch);

String _muteUnavailable(MixerController controller, MixerChannel ch) =>
    controller.store.controlLocked(ch.master ? -1 : ch.channel ?? -1, 'mute')
    ? 'Mute is not open to you'
    : ch.master ||
        ch.channel == null ||
        controller.store.surfaceMuteOffered(ch.channel!)
    ? 'Mute unavailable'
    : 'No send mute on this mixer';

void _showUnavailable(BuildContext context, String? reason) =>
    showConsoleNotice(
      context,
      ConsoleNotice(
        reason ?? 'Not possible now.',
        icon: Icons.block,
        problem: true,
      ),
    );

/// Strip-level mute or solo row. The cell owns the live notifier so a tap
/// rebuilds one strip, not the shell or its siblings.
class MixerToggleCell extends StatelessWidget {
  final MixerChannel channel;
  final MixerController controller;
  final MixerToggleKind kind;
  final int ready;
  final bool Function()? personalMixValid;
  final double visualHeight;
  const MixerToggleCell({
    super.key,
    required this.channel,
    required this.controller,
    required this.kind,
    required this.ready,
    this.personalMixValid,
    required this.visualHeight,
  });

  @override
  Widget build(BuildContext context) {
    final ch = channel;
    final isMaster = ch.master;
    final chIndex = ch.channel;
    final fontSize = visualHeight >= AppDesign.actionLargeHeight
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
        // A mix without its own mute shows the one of the channel. It mutes
        // the channel for everyone, so it cannot be used from here.
        final send =
            !isMaster &&
            chIndex != null &&
            controller.store.sendsOnFaders;
        final ownMute = !send || controller.store.surfaceMuteOffered(chIndex);
        final channelNote = send
            ? controller.store.channelMuteOf(chIndex)
            : null;
        void lock() {
          if (current()) switchMuteLock(context, controller, ch);
        }

        return ListenableBuilder(
          listenable: Listenable.merge([muteNote, groupNote, channelNote]),
          builder: (context, _) => MixerToggle(
            locked: locked,
            reserved: !ownMute,
            onLock: ready & 2 != 0 ? lock : null,
            key: ValueKey(layer),
            label: !send
                ? 'Mute'
                : ownMute
                ? 'Send mute'
                : 'Ch mute',
            short: !send
                ? null
                : ownMute
                ? 'Mute'
                : 'Ch M',
            initial: 'M',
            unavailableReason: ready & 2 != 0
                ? null
                : _muteUnavailable(controller, ch),
            mutedBy:
                groupNote.value.mutedBy ??
                (ownMute && channelNote?.value == true
                    ? 'Channel muted'
                    : null),
            visualHeight: visualHeight,
            fontSize: fontSize,
            channelName:
                isMaster || !ownMute || controller.sendsOnFadersBusName == null
                ? ch.name
                : '${ch.name} send to ${controller.sendsOnFadersBusName}',
            on: ownMute
                ? ready & 2 != 0 && muteNote.value
                : channelNote!.value,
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

  /// Shows what is set elsewhere and cannot be changed from here.
  final bool reserved;
  final VoidCallback? onLock;
  final Color activeColor, activeForeground;
  final double visualHeight, fontSize;
  final VoidCallback? onPressed;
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
      this.reserved = false,
      this.onLock,
      this.visualHeight = AppDesign.touchTarget,
      this.fontSize = AppDesign.sectionTitle,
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
          child: Tooltip(
          // Holding locks the key where it can be locked.
          triggerMode: onLock == null ? null : TooltipTriggerMode.manual,
          message: mutedBy ?? unavailableReason ?? '$label $channelName',
          child: ConsolePressFeedback(
              enabled: onPressed != null,
              child: ConsoleReasonTap(
                  reason: onPressed == null
                      ? mutedBy ?? unavailableReason
                      : null,
                  child: SizedBox(
                  height: math.max(AppDesign.touchTarget, visualHeight),
                  width: double.infinity,
                  child: Center(
                      child: LayoutBuilder(
                          builder: (context, bounds) {
                            final p = ConsolePalette.of(context);
                            final skin = on
                                ? RubberKeySkin.filled(
                                    p, activeColor, activeForeground)
                                : RubberKeySkin.off(p);
                            return _mark(p, TextButton(
                              onPressed: onPressed,
                              onLongPress: onLock,
                              style: TextButton.styleFrom(
                                      backgroundColor: Colors.transparent,
                                      foregroundColor: skin.text,
                                      disabledForegroundColor:
                                          on ? skin.text : p.disabledText,
                                      padding: const EdgeInsets.symmetric(
                                          horizontal: AppDesign.spaceXs),
                                      minimumSize:
                                          Size(bounds.maxWidth, visualHeight),
                                      visualDensity: VisualDensity.standard,
                                      tapTargetSize:
                                          MaterialTapTargetSize.padded,
                                      shape: const RoundedRectangleBorder(
                                          borderRadius: AppDesign.radius),
                                      textStyle: mixerType(context, fontSize,
                                          weight: FontWeight.w600))
                                  .copyWith(
                                animationDuration:
                                    MediaQuery.disableAnimationsOf(context)
                                        ? Duration.zero
                                        : ConsoleMotion.state,
                                backgroundBuilder: rubberBackground(skin,
                                    disabledSkin:
                                        on ? skin : skin.disabled(p)),
                                overlayColor:
                                    WidgetStateProperty.resolveWith((states) {
                                  if (states.contains(WidgetState.pressed)) {
                                    return ConsolePalette.of(context)
                                        .text
                                        .withValues(alpha: .16);
                                  }
                                  if (states.contains(WidgetState.hovered)) {
                                    return ConsolePalette.of(context)
                                        .text
                                        .withValues(alpha: .06);
                                  }
                                  return Colors.transparent;
                                }),
                                side: WidgetStateProperty.resolveWith(
                                    (states) => states
                                            .contains(WidgetState.focused)
                                        ? BorderSide(
                                            color: ConsolePalette.of(context)
                                                .selectedLine)
                                        : const BorderSide(
                                            color: Colors.transparent)),
                              ),
                              child:
                                  ExcludeSemantics(
                                      // One letter where the word does not fit.
                                      child: ConsoleFitText(
                                          [label, ?short, ?initial],
                                          style: TextStyle(fontSize: fontSize),
                                          leastSize: AppDesign.caption))));
                          }))))))));

  /// Marks sit on the upper corners, above the height of the word, so nothing
  /// moves or is covered when one appears.
  Widget _mark(ConsolePalette p, Widget button) {
    final locked = this.locked || (on || reserved) && onPressed == null;
    if (mutedBy == null && !locked) return button;
    // The key can be lower than the room it takes taps in.
    final above = math.max(0.0, (AppDesign.touchTarget - visualHeight) / 2);
    const lock = AppDesign.spaceMd, dot = AppDesign.spaceSm;
    return Stack(children: [
        button,
        if (locked)
          Positioned(
              top: math.max(0, above - lock / 2),
              left: 0,
              child: IgnorePointer(
                  child: const MixerLockMark())),
        if (mutedBy != null)
          Positioned(
              top: math.max(0, above - dot / 2),
              right: 0,
              child: IgnorePointer(
                  child: DecoratedBox(
                      decoration: BoxDecoration(
                          color: on ? activeForeground : activeColor,
                          shape: BoxShape.circle),
                      child: const SizedBox.square(dimension: dot)))),
      ]);
  }
}

/// The small lock on a control that shows its value but cannot be moved.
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
