import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../core/channel_clipboard.dart';
import '../../core/plain_error.dart';
import '../../ui/console.dart';
import '../../widgets/channel_preset_library.dart' show ChannelPasteReview;
import '../controller.dart';
import '../strip_layout.dart';
import 'banks.dart' show mixerSoloAction;
import 'toggle.dart';

/// What can be done with a strip, [at] the place of a secondary click. Only
/// what the strip has is in it. What is null here cannot be done either.
Future<void> showStripMenu(
  BuildContext context,
  MixerController controller,
  MixerChannel ch, {
  required Offset at,
  required int? identityChannel,
  bool gain = false,
  VoidCallback? onOpen,
  VoidCallback? onMembers,
  ValueChanged<BuildContext>? onMixes,
  ValueChanged<BuildContext>? onSettings,
  VoidCallback? onChoose,
  VoidCallback? onEdit,
}) {
  final store = controller.store;
  final index = ch.master ? -1 : ch.channel ?? -1;
  final ready = store.controlReadyNote(index);
  final mute = controller.stripHas(ch, StripElement.mute);
  final locked = controller.muteLocked(ch);
  final solos = store.canClearSolos && controller.hasSolo;
  final scope = controller.faderScope(ch);

  final target = identityChannel == null
      ? null
      : store.captureNameTarget(identityChannel);
  final processing = target == null
      ? null
      : store.captureChannelProcessingTarget(target);

  // A line stands above the first of each part, whichever that is.
  final parts = <List<ConsoleMoreAction Function(bool apart)>>[
    [
      if (onMixes != null)
        (apart) => ConsoleMoreAction('Choose mix', Icons.call_made, onMixes),
      if (onOpen != null)
        (apart) =>
            ConsoleMoreAction('Open channel', Icons.tune, (_) => onOpen()),
      if (onMembers != null)
        (apart) => ConsoleMoreAction(
          'Show its channels',
          Icons.view_column_outlined,
          (_) => onMembers(),
          on: controller.spill?.id == ch.key,
        ),
      if (onSettings != null)
        (apart) => ConsoleMoreAction(
          'Channel settings',
          Icons.edit_outlined,
          onSettings,
        ),
    ],
    [
      if (mute)
        (apart) => ConsoleMoreAction(
          'Mute',
          Icons.volume_off_outlined,
          (context) => toggleStripMute(context, controller, ch, ready.value),
          on: controller.muteNoteOf(ch.channel, ch.master).value,
          keys: 'M',
          apart: apart,
        ),
      if (mute && ready.value & 2 != 0)
        (apart) => ConsoleMoreAction(
          'Lock mute',
          locked ? Icons.lock : Icons.lock_open,
          (context) => switchMuteLock(context, controller, ch),
          on: locked,
          apart: apart,
        ),
      if (controller.stripHas(ch, StripElement.solo))
        (apart) => ConsoleMoreAction(
          'Solo',
          Icons.headphones,
          (context) => toggleStripSolo(context, controller, ch, ready.value),
          on: controller.soloNoteOf(index).value,
          keys: 'S',
          apart: apart,
        ),
      if (solos)
        (apart) => ConsoleMoreAction(
          'Clear solos',
          Icons.headset_off,
          (context) => unawaited(mixerSoloAction(context, controller)),
          apart: apart,
        ),
    ],
    [
      if (!gain && ready.value & 1 != 0)
        (apart) => ConsoleMoreAction(
          'Fader to 0 dB',
          Icons.vertical_align_center,
          (_) => controller.unity(ch, scope: scope),
          unavailableReason: controller.canUnity(ch)
              ? null
              : 'Only within 12 dB of 0 dB, and not while muted.',
          apart: apart,
        ),
      if (controller.stripHas(ch, StripElement.pan) && ready.value & 4 != 0)
        (apart) => ConsoleMoreAction(
          'Center pan',
          Icons.align_horizontal_center,
          (_) {
            if (ready.value & 4 == 0) return;
            final scale = store.mixerPanScale(index);
            controller.setPan(ch, scale?.discrete == true ? scale!.snap(0) : 0);
          },
          apart: apart,
        ),
    ],
    [
      if (processing != null) ...[
        (apart) => ConsoleMoreAction(
          'Copy processing',
          Icons.copy_outlined,
          (context) => unawaited(_copy(context, store, processing)),
          unavailableReason: store.channelProcessingError(processing),
          apart: apart,
        ),
        if (store.channelProcessingCopied(processing))
          (apart) => ConsoleMoreAction(
            'Paste processing',
            Icons.content_paste,
            (context) => unawaited(_paste(context, store, processing)),
            unavailableReason: store.channelProcessingError(
              processing,
              paste: true,
            ),
            apart: apart,
          ),
      ],
    ],
    [
      if (onChoose != null)
        (apart) => ConsoleMoreAction(
          'Several channels',
          Icons.checklist,
          (_) => onChoose(),
          apart: apart,
        ),
      if (onEdit != null)
        (apart) => ConsoleMoreAction(
          'Edit mixer',
          Icons.dashboard_customize_outlined,
          (_) => onEdit(),
          apart: apart,
        ),
    ],
  ];
  return showConsoleMore(context, [
    for (final part in parts)
      for (final (i, action) in part.indexed) action(i == 0),
  ], at: at);
}

Future<void> _copy(
  BuildContext context,
  ChannelClipboardStore store,
  ChannelProcessingTarget target,
) async {
  final error = await store.copyChannelProcessing(target);
  if (!context.mounted) return;
  showConsoleFeedback(
    context,
    error ?? 'Processing copied',
    problem: error != null,
  );
}

Future<void> _paste(
  BuildContext context,
  ChannelClipboardStore store,
  ChannelProcessingTarget target,
) async {
  void tell(String message, {bool problem = false}) {
    if (context.mounted) {
      showConsoleFeedback(context, message, problem: problem);
    }
  }

  try {
    final proposal = await store.prepareChannelProcessingPaste(target);
    if (!context.mounted) return;
    if (proposal.settings == 0) return tell(proposal.status);
    final confirmed = await showConsoleDialog<bool>(
      context,
      builder: (context) => ConsoleDialog(
        title: 'Paste processing?',
        content: ChannelPasteReview(proposal),
        actions: consoleDialogActions(
          context,
          confirmLabel: 'Paste',
          onConfirm: () => Navigator.pop(context, true),
        ),
      ),
    );
    if (confirmed != true) return;
    if (context.mounted) {
      showConsoleFeedback(
        context,
        'Pasting…',
        action: 'Stop',
        onAction: store.cancelChannelProcessing,
      );
    }
    final result = await store.pasteChannelProcessing(proposal);
    tell(result.error ?? proposal.status, problem: !result.ok);
  } catch (error) {
    tell(plainError(error), problem: true);
  }
}
