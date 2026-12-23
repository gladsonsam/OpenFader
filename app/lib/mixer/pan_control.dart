import '../core/channel_views.dart';
import '../core/steps.dart';

/// The surface uses left, centre and right at -1, 0 and +1. Typed values
/// and wire commands use the provider's range and native positions.
class MixerPanScale {
  final Map<String, dynamic> _metadata;
  final List<double> range;
  const MixerPanScale._(this._metadata, this.range);

  static MixerPanScale? from(Map<String, dynamic>? metadata) {
    final range = parameterRange(metadata);
    if (metadata == null ||
        range == null ||
        parameterDetent(metadata, range.first) == null) {
      return null;
    }
    return MixerPanScale._(metadata, range);
  }

  double get _span => range.last - range.first;
  bool get discrete => _metadata.containsKey('detents');
  double position(double value) =>
      (2 * (value - range.first) / _span - 1).clamp(-1.0, 1.0);

  double value(double position) {
    final amount = range.first + (position.clamp(-1.0, 1.0) + 1) * _span / 2;
    return parameterDetent(_metadata, amount.clamp(range.first, range.last))!;
  }

  double snap(double normalized) => position(value(normalized));

  double nudge(double normalized, int direction) {
    if (!discrete) {
      final next = stepped(normalized, direction * .05, min: -1);
      // The middle is a stop too.
      return next.abs() < .025 ? 0 : next;
    }
    final current = value(normalized);
    var start = range.first;
    for (final run in _metadata['detents'] as List) {
      final end = (run['end'] as num).toDouble();
      if (current < end || direction < 0 && current == end) {
        final step = (end - start) / (run['intervals'] as int);
        return snap(position(current + direction * step));
      }
      start = end;
    }
    return normalized;
  }
}

typedef MixerPanDrag = ({
  void Function(double value) move,
  void Function(bool cancel) finish,
});
