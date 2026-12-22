import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../text/console_text.dart';
import 'console_panel.dart';

/// Work with real steps, in one card that keeps its size. The step, a hint
/// and a failure all have their own place, so nothing moves between them.
class ConsoleProgressCard extends StatelessWidget {
  final String title;
  final String detail;

  /// What is being done now, and how much of it.
  final String step;
  final String count;

  /// Null while there is nothing to count.
  final double? value;

  /// Why it takes long, or what went wrong, with the next step.
  final String message;
  final bool failed;
  final List<Widget> actions;

  const ConsoleProgressCard({
    super.key,
    required this.title,
    required this.step,
    this.detail = '',
    this.count = '',
    this.value,
    this.message = '',
    this.failed = false,
    this.actions = const [],
  });

  static const _messageLines = 3;

  @override
  Widget build(BuildContext context) {
    final small = consoleTextStyle(context, ConsoleTextRole.body);
    final line = MediaQuery.textScalerOf(context).scale(small.fontSize!) * 1.4;
    Widget text(
      String value,
      ConsoleTextRole role, [
      ConsoleTextTone tone = ConsoleTextTone.normal,
    ]) => ConsoleText(
      value,
      role: role,
      tone: tone,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    );
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: AppDesign.dialogMaxWidth),
      child: ConsolePanel(
        padding: const EdgeInsets.all(AppDesign.spaceXl),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            text(title, ConsoleTextRole.sheetTitle),
            const SizedBox(height: AppDesign.spaceXs),
            text(detail, ConsoleTextRole.body, ConsoleTextTone.muted),
            const SizedBox(height: AppDesign.spaceXl),
            ConsoleProgressBar(
              value: failed ? 0 : value,
              label: count.isEmpty ? step : '$step, $count',
            ),
            const SizedBox(height: AppDesign.spaceMd),
            Row(
              spacing: AppDesign.spaceMd,
              children: [
                Expanded(
                  child: text(
                    step,
                    ConsoleTextRole.controlLabel,
                    failed ? ConsoleTextTone.danger : ConsoleTextTone.normal,
                  ),
                ),
                Text(
                  count,
                  style: consoleTextStyle(
                    context,
                    ConsoleTextRole.controlLabel,
                    tone: ConsoleTextTone.muted,
                  ).copyWith(fontFeatures: const [FontFeature.tabularFigures()]),
                ),
              ],
            ),
            const SizedBox(height: AppDesign.spaceSm),
            SizedBox(
              height: line * _messageLines,
              child: Semantics(
                liveRegion: true,
                child: Text(
                  message,
                  maxLines: _messageLines,
                  overflow: TextOverflow.ellipsis,
                  style: small.copyWith(
                    height: 1.4,
                    color: consoleTextColor(
                      context,
                      failed ? ConsoleTextTone.normal : ConsoleTextTone.muted,
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(height: AppDesign.spaceMd),
            SizedBox(
              height: AppDesign.touchTarget,
              child: Row(
                mainAxisAlignment: MainAxisAlignment.end,
                spacing: AppDesign.spaceSm,
                children: actions,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A bar that fills by [value], or runs while there is nothing to count.
class ConsoleProgressBar extends StatelessWidget {
  final double? value;
  final String label;
  const ConsoleProgressBar({super.key, required this.value, required this.label});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return TickerMode(
      enabled: !MediaQuery.disableAnimationsOf(context),
      child: LinearProgressIndicator(
        value: value,
        minHeight: AppDesign.valueBarHeight,
        color: p.accent,
        backgroundColor: p.linePanel,
        borderRadius: AppDesign.radius,
        semanticsLabel: label,
      ),
    );
  }
}
