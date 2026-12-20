import 'dart:typed_data';

typedef _Field = (String, String);

/// Each physical send adjustment needs exact evidence on all coupled legs.
/// Reordering is harmless, duplicate or missing observations are not.
final class SendReceipt {
  final _expected = <_Field, (_Field, double)>{};
  bool _valid = true;

  // JSON may spell a native float as a shortest decimal or its exact widened
  // double. Compare the provider's actual precision, without a dB tolerance.
  static double? number(Object? value) {
    if (value is! num || !value.isFinite) return null;
    final result = (Float32List(1)..[0] = value.toDouble()).first;
    return result.isFinite && (result != 0 || value == 0) ? result : null;
  }

  void expect((String, String) field, (String, String) owner, double value) {
    if (_expected.containsKey(field)) _valid = false;
    _expected[field] = (owner, value);
  }

  bool matches(
    Object? progress, {
    required bool complete,
    required int changes,
  }) {
    if (!_valid ||
        progress is! Map ||
        progress['confirmed'] is! int ||
        progress['attempted'] is! int ||
        !progress.containsKey('pending')) {
      return false;
    }
    final reads = progress['readbacks'];
    if (reads is! List || reads.length > _expected.length) return false;
    final remaining = Map.of(_expected);
    final writes = <_Field>{};
    for (final read in reads) {
      if (read is! Map) return false;
      final expected = remaining.remove((read['key'], read['field']));
      final observed = number(read['value']);
      if (expected == null ||
          observed == null ||
          observed != number(expected.$2)) {
        return false;
      }
      writes.add(expected.$1);
    }
    final pending = progress['pending'];
    if (pending != null) {
      if (pending is! List || pending.length != 2) return false;
      final key = (pending.first, pending.last);
      if (remaining[key]?.$1 != key) return false;
    }
    return writes.length == progress['confirmed'] &&
        writes.length + (pending == null ? 0 : 1) == progress['attempted'] &&
        !remaining.values.any((entry) => writes.contains(entry.$1)) &&
        (!complete || (remaining.isEmpty && writes.length == changes));
  }
}
