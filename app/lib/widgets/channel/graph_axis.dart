import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// Writes the numbers of a horizontal axis. [labels] are a text and its place,
/// the most important first. One that would touch an earlier one is left out.
void paintAxisLabels(
  Canvas canvas,
  Iterable<(String, double)> labels, {
  required double centreY,
  required TextStyle style,
}) {
  final taken = <({double left, double right})>[];
  for (final (value, x) in labels) {
    final text = TextPainter(
      text: TextSpan(text: value, style: style),
      textDirection: TextDirection.ltr,
    )..layout();
    final left = x - text.width / 2, right = x + text.width / 2;
    const gap = AppDesign.spaceSm;
    if (taken.every((t) => right + gap <= t.left || left - gap >= t.right)) {
      taken.add((left: left, right: right));
      text.paint(canvas, Offset(left, centreY - text.height / 2));
    }
    text.dispose();
  }
}
