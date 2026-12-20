import 'package:material_ui/material_ui.dart';

import '../core/feedback_eq.dart';
import '../design.dart';
import '../engine.dart' show AudioSpectrumFrame;
import '../palette.dart';
import '../ui/controls/console_button.dart';
import '../ui/controls/console_icon_button.dart';

/// Existing workspace toolbar, with no reserved space when nothing is pending.
class PendingFeedbackEqButton extends StatelessWidget {
  final FeedbackEqStore store;
  const PendingFeedbackEqButton({super.key, required this.store});

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: store.feedbackReview,
    builder: (context, view, _) {
      if (view == null || !view.pending) return const SizedBox.shrink();
      final applied = view.phase == FeedbackEqPhase.applied;
      return Padding(
        padding: const EdgeInsets.only(left: AppDesign.spaceSm),
        child: ConsoleIconButton(
          label: 'Review EQ cut · ${view.strip}',
          filled: true,
          onPressed: () => showFeedbackEq(context, store),
          child: Icon(
            applied ? Icons.undo : Icons.warning_amber_outlined,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).amber,
          ),
        ),
      );
    },
  );
}

/// True only for the optional read-only band selection. An applied cut and
/// its restore receipt belong to the workspace, independently of this route.
Future<bool> showFeedbackEq(
  BuildContext context,
  FeedbackEqStore store, {
  AudioSpectrumFrame? frame,
  int? selectBand,
}) async {
  if (!store.openFeedbackReview(frame)) return false;
  try {
    return await showDialog<bool>(
          context: context,
          animationStyle: AnimationStyle.noAnimation,
          builder: (dialog) => ValueListenableBuilder(
            valueListenable: store.feedbackReview,
            builder: (context, view, _) {
              if (view == null) {
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (dialog.mounted &&
                      ModalRoute.of(dialog)?.isCurrent == true) {
                    Navigator.pop(dialog, false);
                  }
                });
                return const SizedBox.shrink();
              }
              return _FeedbackDialog(
                store: store,
                view: view,
                selectBand: selectBand,
              );
            },
          ),
        ) ??
        false;
  } finally {
    store.closeFeedbackReview();
  }
}

String _db(double value) =>
    double.parse(value.toStringAsFixed(2))
        .toString()
        .replaceFirst(RegExp(r'\.0$'), '');

class _FeedbackDialog extends StatelessWidget {
  final FeedbackEqStore store;
  final FeedbackEqView view;
  final int? selectBand;
  const _FeedbackDialog({
    required this.store,
    required this.view,
    this.selectBand,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final cut = view.cut;
    final working = view.busy != null;
    final preview = view.phase == FeedbackEqPhase.preview;
    final applied = view.phase == FeedbackEqPhase.applied;
    final range = '${view.low.round()}–${view.high.round()} Hz';
    final title = !view.pending
        ? 'Possible feedback'
        : applied
        ? 'EQ cut active'
        : 'Check EQ';
    void close() => Navigator.pop(context, false);
    Widget action(
      String label,
      FeedbackEqAction action, {
      bool primary = false,
    }) => ConsoleButton(
      label: label,
      variant: primary ? ConsoleButtonVariant.primary : ConsoleButtonVariant.secondary,
      onPressed: () => store.feedbackAction(view, action),
    );
    return AlertDialog(
      backgroundColor: ConsolePalette.of(context).panel,
      scrollable: true,
      title: Row(
        children: [
          Expanded(
            child: Text(
              title,
              style: AppDesign.type(18, weight: FontWeight.w600),
            ),
          ),
          if (view.pending || working)
            ConsoleIconButton(
              label: 'Close review',
              onPressed: close,
              child: const Icon(Icons.close, size: 20),
            ),
        ],
      ),
      content: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(cut == null ? view.strip : '${view.strip} · Band ${cut.band}'),
          Text(
            cut == null ? range : '${cut.frequency.round()} Hz · $range',
            style: AppDesign.type(14, color: palette.mutedText),
          ),
          if (cut != null) ...[
            const SizedBox(height: AppDesign.spaceSm),
            Semantics(
              label:
                  'Gain from ${_db(cut.before)} to ${_db(cut.after)} decibels',
              excludeSemantics: true,
              child: Wrap(
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: AppDesign.spaceSm,
                children: [
                  Text(
                    _db(cut.before),
                    style: AppDesign.type(22, color: palette.mutedText),
                  ),
                  Icon(Icons.arrow_forward, color: palette.mutedText, size: 18),
                  Text(
                    '${_db(cut.after)} dB',
                    style: AppDesign.type(
                      22,
                      weight: FontWeight.w600,
                      color: palette.amber,
                    ),
                  ),
                ],
              ),
            ),
          ],
          if (working) ...[
            const SizedBox(height: AppDesign.spaceMd),
            const LinearProgressIndicator(),
          ] else if (view.message != null || preview) ...[
            const SizedBox(height: AppDesign.spaceSm),
            Text(
              view.message ?? 'A steady note can look similar.',
              style: AppDesign.type(14, color: palette.mutedText),
            ),
          ],
        ],
      ),
      actions: working
          ? const []
          : [
              if (!view.pending)
                ConsoleButton(
                  label: preview ? 'Cancel' : 'Done',
                  onPressed: close,
                ),
              if (preview && cut != null)
                action(
                  'Cut ${_db(cut.before - cut.after)} dB',
                  FeedbackEqAction.apply,
                  primary: true,
                ),
              if (view.phase == FeedbackEqPhase.refused && selectBand != null)
                ConsoleButton(
                  label: 'Select band $selectBand',
                  onPressed: () => Navigator.pop(context, true),
                ),
              if (applied) ...[
                action('Keep', FeedbackEqAction.keep),
                action('Restore', FeedbackEqAction.restore, primary: true),
              ],
              if (view.phase == FeedbackEqPhase.verify)
                action('Check', FeedbackEqAction.status, primary: true),
              if (const {
                FeedbackEqPhase.stale,
                FeedbackEqPhase.uncertain,
                FeedbackEqPhase.lost,
              }.contains(view.phase))
                action('Dismiss', FeedbackEqAction.dismiss),
            ],
      shape: const RoundedRectangleBorder(borderRadius: AppDesign.radius),
      actionsOverflowButtonSpacing: AppDesign.spaceSm,
      buttonPadding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
    );
  }
}
