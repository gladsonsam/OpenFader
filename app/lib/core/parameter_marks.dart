import 'dart:math' as math;

import 'channel_views.dart' show ParameterStep, ParameterStepValues;

/// [db] on the scale of [step], without needless decimals.
String parameterMark(ParameterStep step, double db) {
  final text = db
      .abs()
      .toStringAsFixed(step.decimals)
      .replaceFirst(RegExp(r'\.0+$'), '');
  return db > 0
      ? '+$text'
      : db < 0
      ? '−$text'
      : text;
}

/// The numbers beside a control with the range of [step], from 0 to 1 over
/// [travel]. Both limits have one; the others are round, at least [spacing]
/// apart, and at a value the control can have.
Iterable<(double, String)> parameterMarks(
  ParameterStep step,
  double travel,
  double spacing,
) sync* {
  final span = step.max - step.min;
  final gap = spacing * span / travel;
  // Twice the least distance, so that the numbers stay calm.
  final minimum = math.max(step.size, gap * 2);
  final base = math
      .pow(10, (math.log(minimum) / math.ln10).floor())
      .toDouble();
  final interval =
      const [
        1,
        2,
        5,
        10,
      ].firstWhere((unit) => unit * base >= minimum, orElse: () => 10) *
      base;
  (double, String) mark(double db) =>
      ((db - step.min) / span, parameterMark(step, db));
  yield mark(step.min);
  var last = step.min;
  for (var i = (step.min / interval).ceil(); i * interval < step.max; i++) {
    final db = step.snap(i * interval);
    if (db - last < gap || step.max - db < gap) continue;
    last = db;
    yield mark(db);
  }
  yield mark(step.max);
}
