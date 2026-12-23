import 'dart:math' as math;

import 'xair_fx_display.dart';

/// Discrete, provider-defined mapping from an FX value to its display units.
abstract interface class FxPositionScale {
  double get min;
  double get max;
  int get steps;
  String get unit;
  int position(double normalized);
  double display(int position);
  double entry(double value);
  String entryText(int position);
  String text(int position);
  FxTapSequence? startTapping();
}

/// One provider's tap history for one advertised control. A null result
/// records a beat without requesting a parameter write.
abstract interface class FxTapSequence {
  double? tap(int elapsedMilliseconds);
}

/// Tapping for the parameter that the provider names. Its own scale comes first.
FxTapSequence? fxTapSequence(String driver, Map? metadata) =>
    fxPositionScale(driver, metadata)?.startTapping() ??
    _RangeTaps.fromMetadata(metadata);

/// Taps on a plain range of milliseconds or hertz.
class _RangeTaps implements FxTapSequence {
  _RangeTaps(this.min, this.max, {required this.rate, required this.log});
  final double min, max;
  final bool rate, log;
  final _intervals = <int>[];
  int? _last;

  /// Shorter is a double tap, and after longer a new tempo starts.
  static const _shortest = 100, _longest = 3000;

  static _RangeTaps? fromMetadata(Map? metadata) {
    final min = metadata?['min'], max = metadata?['max'];
    final unit = metadata?['unit'], scale = metadata?['scale'];
    if (min is! num ||
        max is! num ||
        !min.isFinite ||
        !max.isFinite ||
        min <= 0 ||
        max < min * 2 ||
        unit != 'ms' && unit != 'Hz' ||
        scale != 'lin' && scale != 'log') {
      return null;
    }
    return _RangeTaps(
      min.toDouble(),
      max.toDouble(),
      rate: unit == 'Hz',
      log: scale == 'log',
    );
  }

  @override
  double? tap(int elapsedMilliseconds) {
    final last = _last;
    if (last != null && elapsedMilliseconds - last < _shortest) return null;
    _last = elapsedMilliseconds;
    if (last == null) return null;
    final period = elapsedMilliseconds - last;
    if (period > _longest) {
      _intervals.clear();
      return null;
    }
    int mean() => _intervals.reduce((a, b) => a + b) ~/ _intervals.length;
    if (_intervals.isNotEmpty) {
      final before = mean();
      if ((period - before).abs() * 10 > before) _intervals.clear();
    }
    _intervals.add(period);
    if (_intervals.length > 4) _intervals.removeAt(0);
    var value = rate ? 1000 / mean() : mean().toDouble();
    // A slower or faster beat than the effect can follow keeps its pulse.
    while (value > max) {
      value /= 2;
    }
    while (value < min) {
      value *= 2;
    }
    return log
        ? math.log(value / min) / math.log(max / min)
        : (value - min) / (max - min);
  }
}

FxPositionScale? fxPositionScale(String driver, Map? metadata) =>
    switch (driver) {
      'xair' => XairHallScale.fromMetadata(metadata),
      _ => null,
    };
