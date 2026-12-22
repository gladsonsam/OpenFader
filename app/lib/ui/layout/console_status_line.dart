import 'package:material_ui/material_ui.dart';

import '../../palette.dart';
import '../motion.dart';
import '../overlays/console_feedback.dart';
import '../text/console_text.dart';

/// A bar that moves while something is read or sent. Its height stays when it
/// is done, so nothing below it jumps.
class ConsoleBusyBar extends StatelessWidget {
  final bool busy;

  /// How far it is, from 0 to 1, or null where that is not known.
  final double? value;

  /// Draws a line in its place while nothing happens.
  final bool divider;
  final Color? color;
  const ConsoleBusyBar({
    super.key,
    required this.busy,
    this.value,
    this.divider = false,
    this.color,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return SizedBox(
      height: 2,
      child: busy
          ? LinearProgressIndicator(
              value: value,
              minHeight: 2,
              color: color ?? p.accent,
              backgroundColor: p.linePanel,
            )
          : divider
          ? ColoredBox(color: p.line)
          : null,
    );
  }
}

/// One line for what went wrong or what happened. The line is there before the
/// message is, so the controls around it keep their place. A tap shows a
/// message that is too long for it.
class ConsoleStatusLine extends StatelessWidget {
  final String? message;
  final ConsoleTextTone tone;
  final ConsoleTextRole role;
  final EdgeInsets padding;
  const ConsoleStatusLine(
    this.message, {
    super.key,
    this.tone = ConsoleTextTone.warning,
    this.role = ConsoleTextRole.controlLabel,
    this.padding = EdgeInsets.zero,
  });

  static const _lineHeight = 1.35;

  /// The room it takes without its padding.
  static double heightOf(
    BuildContext context, [
    ConsoleTextRole role = ConsoleTextRole.controlLabel,
  ]) => (MediaQuery.textScalerOf(context).scale(role.size) * _lineHeight)
      .ceilToDouble();

  @override
  Widget build(BuildContext context) {
    final text = message;
    return Padding(
      padding: padding,
      child: SizedBox(
        height: heightOf(context, role),
        child: AnimatedSwitcher(
          duration: MediaQuery.disableAnimationsOf(context)
              ? Duration.zero
              : ConsoleMotion.state,
          layoutBuilder: (current, previous) => Stack(
            fit: StackFit.expand,
            children: [...previous, ?current],
          ),
          child: text == null || text.isEmpty
              ? const SizedBox.expand()
              : LayoutBuilder(
                  key: ValueKey(text),
                  builder: (context, box) {
                    final style = consoleTextStyle(
                      context,
                      role,
                      tone: tone,
                    ).copyWith(height: _lineHeight);
                    final painter = TextPainter(
                      text: TextSpan(text: text, style: style),
                      maxLines: 1,
                      textDirection: TextDirection.ltr,
                      textScaler: MediaQuery.textScalerOf(context),
                    )..layout(maxWidth: box.maxWidth);
                    final long = painter.didExceedMaxLines;
                    painter.dispose();
                    return Semantics(
                      liveRegion: true,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTap: long
                            ? () => showConsoleFeedback(context, text)
                            : null,
                        child: Text(
                          text,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: style,
                        ),
                      ),
                    );
                  },
                ),
        ),
      ),
    );
  }
}
