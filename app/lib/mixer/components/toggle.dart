import '../../palette.dart';

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../design.dart';
import '../../ui/motion.dart';
import '../../ui/controls/console_key.dart';
import '../../design.dart';
import 'banks.dart' show mixerSoloAction;

/// Which live state a [MixerToggleCell] binds to. Both kinds share the same
/// readiness gate, touch target and semantic toggle contract.
enum MixerToggleKind { mute, solo }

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
        return ListenableBuilder(
          listenable: Listenable.merge([muteNote, groupNote]),
          builder: (context, _) => MixerToggle(
            key: ValueKey(layer),
            label: !isMaster && controller.store.sendsOnFaders
                ? 'Ch mute'
                : 'Mute',
            initial: 'M',
            unavailableReason: ready & 2 != 0
                ? null
                : isMaster ||
                      chIndex == null ||
                      controller.store.surfaceMuteOffered(chIndex)
                ? 'Mute unavailable'
                : 'No send mute on this mixer',
            mutedBy: groupNote.value.mutedBy,
            visualHeight: visualHeight,
            fontSize: fontSize,
            channelName: isMaster || controller.sendsOnFadersBusName == null
                ? ch.name
                : '${ch.name} send to ${controller.sendsOnFadersBusName}',
            on: ready & 2 != 0 && muteNote.value,
            activeColor: ConsolePalette.of(context).mute,
            activeForeground: ConsolePalette.of(context).onDanger,
            onPressed: ready & 2 != 0
                ? () {
                    if (current()) controller.toggleMute(ch, guard: current);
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
  final String? initial;
  final String? unavailableReason;
  final String? mutedBy;
  final bool on;
  final Color activeColor, activeForeground;
  final double visualHeight, fontSize;
  final VoidCallback? onPressed;
  const MixerToggle(
      {super.key,
      required this.label,
      this.initial,
      required this.channelName,
      this.unavailableReason,
      this.mutedBy,
      required this.on,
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
      toggled: on,
      label: [
        mutedBy == null ? '$channelName $label' : '$channelName local mute',
        ?unavailableReason,
        ?mutedBy,
      ].join(', '),
      child: Tooltip(
          message: mutedBy ?? unavailableReason ?? '$label $channelName',
          child: ConsolePressFeedback(
              enabled: onPressed != null,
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
                            return _markGroup(TextButton(
                              onPressed: onPressed,
                              style: TextButton.styleFrom(
                                      backgroundColor: Colors.transparent,
                                      foregroundColor: skin.text,
                                      disabledForegroundColor: p.mutedText,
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
                                    disabledSkin: skin.disabled(p)),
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
                                      // One letter where the word is cut off.
                                      child: Text(
                                          bounds.maxWidth < AppDesign.controlHeight
                                              ? initial ?? label
                                              : label,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis))));
                          }))))));

  Widget _markGroup(Widget button) {
    if (mutedBy == null) return button;
    return Stack(children: [
      button,
      Positioned(
          top: 4,
          right: 4,
          child: IgnorePointer(
              child: DecoratedBox(
                  decoration: BoxDecoration(
                      color: on ? activeForeground : activeColor,
                      shape: BoxShape.circle),
                  child: const SizedBox.square(dimension: 7)))),
    ]);
  }
}
