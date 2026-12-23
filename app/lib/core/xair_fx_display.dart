import 'dart:typed_data';
import 'dart:math' as math;
import 'fx_position_scale.dart';

// Display-space numeric entry rounds to the nearest stored position.
// Rounding occurs after conversion to the vendor's float32 input domain.
double xairDeesserEntry(double display) {
  final value = Float32List(1)..[0] = display;
  value[0] = value[0] + 0.5;
  return value[0].truncate().clamp(0, 50) / 50;
}

double _f32(double v) => (Float32List(1)..[0] = v)[0];

class XairHallScale implements FxPositionScale {
  const XairHallScale(
    this.min,
    this.max,
    this.steps,
    this.logarithmic,
    this.unit,
    this.precision, {
    this.format,
  });
  @override
  final double min;
  @override
  final double max;
  @override
  final int steps;
  final bool logarithmic;
  @override
  final String unit;
  final int precision;
  final String? format;

  static XairHallScale? fromMetadata(Map? metadata) {
    final legacy = forMarker(metadata?['scale']);
    if (legacy != null) return legacy;
    if (metadata?['scale'] == 'xair_deesser_steps') {
      return const XairHallScale(0, 50, 50, false, '', 1);
    }
    if (metadata?['scale'] != 'xair_positions') return null;
    final position = metadata?['position'];
    final min = metadata?['min'];
    final max = metadata?['max'];
    final unit = metadata?['unit'];
    if (position is! Map || min is! num || max is! num || unit is! String) {
      return null;
    }
    final steps = position['steps'];
    final precision = position['precision'];
    final curve = position['curve'];
    final format = position['format'];
    if (!min.isFinite ||
        !max.isFinite ||
        max <= min ||
        steps is! int ||
        steps < 1 ||
        steps > 65536 ||
        precision is! int ||
        precision < 0 ||
        precision > 6 ||
        (format != null && format != 'signed' && format != 'kilo') ||
        (format == 'kilo' && (unit != 'Hz' || min < 0 || precision > 1)) ||
        (curve != 'linear' && curve != 'log') ||
        (curve == 'log' && min <= 0)) {
      return null;
    }
    final low = _f32(min.toDouble());
    final high = _f32(max.toDouble());
    final span = _f32(high - low);
    if (!low.isFinite || !high.isFinite || !span.isFinite || span <= 0) {
      return null;
    }
    if (curve == 'log') {
      final ratio = _f32(high / low);
      final step = _f32(_f32(math.log(ratio)) / steps);
      if (low <= 0 || !ratio.isFinite || !step.isFinite || step <= 0) {
        return null;
      }
    }
    return XairHallScale(
      min.toDouble(),
      max.toDouble(),
      steps,
      curve == 'log',
      unit,
      precision,
      format: format as String?,
    );
  }

  static XairHallScale? forMarker(Object? marker) => switch (marker) {
        'xair_hall_predelay' =>
          const XairHallScale(0, 200, 100, false, 'ms', 0),
        'xair_hall_decay' => const XairHallScale(0.2, 5, 50, true, 's', 2),
        'xair_hall_size' => const XairHallScale(2, 100, 49, false, '', 0),
        'xair_hall_damping' =>
          const XairHallScale(1000, 20000, 24, true, 'Hz', 0),
        'xair_hall_hicut' => const XairHallScale(200, 20000, 50, true, 'Hz', 0),
        'xair_hall_diffusion' => const XairHallScale(1, 30, 29, false, '', 0),
        'xair_hall_level' => const XairHallScale(-12, 12, 48, false, 'dB', 1),
        'xair_hall_locut' => const XairHallScale(10, 500, 50, true, 'Hz', 0),
        'xair_hall_bassmult' => const XairHallScale(0.5, 2, 50, true, '', 2),
        'xair_hall_spread' => const XairHallScale(0, 50, 50, false, '', 0),
        'xair_hall_shape' => const XairHallScale(0, 250, 50, false, '', 0),
        'xair_hall_modspeed' => const XairHallScale(0, 100, 20, false, '', 0),
        _ => null,
      };

  @override
  int position(double normalized) =>
      _f32(_f32(normalized) * _f32(steps + 0.5)).truncate().clamp(0, steps);
  double get _logStep =>
      _f32(_f32(math.log(_f32(_f32(max) / _f32(min)))) / steps);
  @override
  double display(int p) => logarithmic
      ? _f32(_f32(min) * _f32(math.exp(_f32(_logStep * p))))
      : _f32(_f32(min) + _f32(_f32(_f32(_f32(max) - _f32(min)) * p) / steps));
  @override
  double entry(double value) {
    if (!logarithmic && min == 0 && max == 50 && steps == 50) {
      return xairDeesserEntry(value);
    }
    final v = _f32(value);
    final raw = logarithmic
        ? _f32(_f32(math.log(_f32(v / _f32(min)))) / _logStep)
        : _f32(_f32(_f32(v - _f32(min)) * steps) / _f32(_f32(max) - _f32(min)));
    return _f32(raw + 0.5).truncate().clamp(0, steps) / steps;
  }

  // Some adjacent positions have the same rack label. Keep the editor in
  // base units and use enough digits to select the original position.
  @override
  String entryText(int p) {
    final bound = p == 0 ? min : p == steps ? max : null;
    final value = bound ?? display(p).clamp(min, max).toDouble();
    for (var digits = precision; digits <= 10; digits++) {
      final text = value.toStringAsFixed(digits);
      final parsed = double.parse(text);
      if (bound != null && parsed != bound) continue;
      if (parsed >= min && parsed <= max && position(entry(parsed)) == p) {
        return text;
      }
    }
    return value.toString();
  }

  @override
  String text(int p) {
    final value = display(p);
    if (format == 'kilo') {
      // Edit rounds in Hz before switching to kHz and one
      // extra digit. Numeric entry always stays in the original Hz.
      final rounded = value + _f32(0.5 / math.pow(10, precision));
      if (rounded >= 1000) {
        final digits = precision + 1;
        final kilo = rounded / 1000;
        final fraction = ((kilo - kilo.truncate()) * math.pow(10, digits))
            .truncate()
            .toString()
            .padLeft(digits, '0');
        return '${kilo.truncate()}.$fraction k$unit';
      }
    } else if (unit == 'Hz' && value >= 1000) {
      return '${(value / 1000).toStringAsFixed(value < 10000 ? 2 : 1)} kHz';
    }
    final prefix = format == 'signed' && !value.isNegative ? '+' : '';
    final number = '$prefix${value.toStringAsFixed(precision)}';
    return unit.isEmpty ? number : '$number $unit';
  }

  @override
  FxTapSequence? startTapping() {
    if (min <= 0 || max <= min) return null;
    final speed = unit == 'Hz' && logarithmic;
    if (!speed && (unit != 'ms' || logarithmic || max - min != steps)) {
      return null;
    }
    final shortest = speed ? 1000 / max : min;
    final longest = math.min(5000.0, speed ? 1000 / min : max);
    if (longest < 500 || shortest > longest) return null;
    return _XairTaps(this, shortest, longest);
  }
}

/// Edit 1.8 seeds all four intervals from the first valid pair. After a
/// tempo change the current tap starts a new pair. Short double taps are
/// ignored without losing the established average.
class _XairTaps implements FxTapSequence {
  _XairTaps(this.scale, this.shortest, this.longest);
  final XairHallScale scale;
  final double shortest, longest;
  final _intervals = <int>[];
  int? _last;

  int get _mean => _intervals.reduce((a, b) => a + b) ~/ _intervals.length;

  @override
  double? tap(int elapsedMilliseconds) {
    final last = _last;
    _last = elapsedMilliseconds;
    if (last == null) return null;
    final period = elapsedMilliseconds - last;
    if (period < shortest) return null;
    final previous = _intervals.isEmpty ? period : _mean;
    if (period > longest || (period - previous).abs() * 10 > previous) {
      _intervals.clear();
      return null;
    }
    if (_intervals.isEmpty) {
      _intervals.addAll(List.filled(4, period));
    } else {
      _intervals.removeAt(0);
      _intervals.add(period);
    }
    final ms = _mean;
    final value = scale.unit == 'Hz' ? 1000 / ms : ms.toDouble();
    if (value < scale.min || value > scale.max) return null;
    return scale.entry(value);
  }
}
