import 'package:flutter/foundation.dart';

/// What a take is listened to for. The recorder computer measures, so an
/// unknown kind can come from a newer one.
enum TakeProblem { clipping, hot, weak, hum, ring, rumble }

/// A filter that helps: a bell, or a low cut without gain and width.
@immutable
class CheckFilter {
  final double hz;
  final ({double db, double q})? bell;
  const CheckFilter(this.hz, [this.bell]);

  static CheckFilter? read(Object? value) => switch (value) {
    {'type': 'low_cut', 'hz': final num hz} => CheckFilter(hz.toDouble()),
    {
      'type': 'bell',
      'hz': final num hz,
      'db': final num db,
      'q': final num q,
    } =>
      CheckFilter(hz.toDouble(), (db: db.toDouble(), q: q.toDouble())),
    _ => null,
  };

  Map<String, Object> toJson() => switch (bell) {
    null => {'type': 'low_cut', 'hz': hz},
    (:final db, :final q) => {'type': 'bell', 'hz': hz, 'db': db, 'q': q},
  };

  String get words => switch (bell) {
    null => 'Low cut at ${checkHz(hz)}',
    (:final db, :final q) =>
      '${db < 0 ? 'Cut' : 'Raise'} ${checkDb(db.abs())} at ${checkHz(hz)}, '
          'Q ${checkNumber(q)}',
  };
}

@immutable
class CheckFinding {
  final TakeProblem problem;
  final Map<String, Object?> values;
  final List<CheckFilter> filters;

  /// Makes the filtered sound as loud as before.
  final double gainDb;

  /// A good place in the take to hear it.
  final int frame;
  const CheckFinding(
    this.problem,
    this.values,
    this.filters,
    this.gainDb,
    this.frame,
  );

  static CheckFinding? read(Object? value) {
    if (value is! Map) return null;
    final told = value['problem'];
    if (told is! Map || told.length != 1) return null;
    final MapEntry(:key, value: values) = told.entries.first;
    final problem = TakeProblem.values.asNameMap()[key];
    final frame = value['frame'];
    if (problem == null || values is! Map || frame is! num) return null;
    final filters = value['filters'];
    return CheckFinding(
      problem,
      Map<String, Object?>.from(values),
      [
        if (filters is List)
          for (final filter in filters) ?CheckFilter.read(filter),
      ],
      (value['gain_db'] as num? ?? 0).toDouble(),
      frame.toInt(),
    );
  }

  double _value(String key) => (values[key] as num? ?? 0).toDouble();

  String get title => switch (problem) {
    TakeProblem.clipping => 'Distorts',
    TakeProblem.hot => 'Almost distorts',
    TakeProblem.weak => 'Weak signal',
    TakeProblem.hum => 'Mains hum',
    TakeProblem.ring => 'Rings at ${checkHz(_value('hz'))}',
    TakeProblem.rumble => 'Low rumble',
  };

  /// How far the preamp gain should go, where that helps.
  double? get gain => switch (problem) {
    TakeProblem.clipping => -6,
    TakeProblem.hot => -_value('lower_db'),
    TakeProblem.weak => _value('raise_db'),
    _ => null,
  };

  /// What to do about it.
  String get advice => switch (problem) {
    TakeProblem.clipping =>
      'It hit full scale. Lower the preamp gain by 6 dB, then listen again.',
    TakeProblem.hot =>
      'Peaks at ${checkDb(_value('peak_db'))}. '
          'Lower the preamp gain by ${checkDb(_value('lower_db'))}.',
    TakeProblem.weak =>
      'Peaks at ${checkDb(_value('peak_db'))}. Move closer to the mic, '
          'or raise the preamp gain by up to ${checkDb(_value('raise_db'))}.',
    TakeProblem.hum =>
      '${checkHz(_value('hz'))} from the power. Try another cable, '
          'a DI box with ground lift, or another power outlet.',
    TakeProblem.ring ||
    TakeProblem.rumble => filters.map((f) => f.words).join(', '),
  };
}

@immutable
class CheckedChannel {
  final int track;
  final bool silent;
  final List<CheckFinding> findings;
  const CheckedChannel(this.track, this.silent, this.findings);
}

@immutable
class TakeCheck {
  final List<CheckedChannel> channels;
  final double checkedSeconds, takeSeconds;
  const TakeCheck(this.channels, this.checkedSeconds, this.takeSeconds);

  factory TakeCheck.read(Map<String, dynamic> value) {
    final channels = value['channels'];
    if (channels is! List) throw const FormatException('Invalid check');
    return TakeCheck(
      [
        for (final channel in channels)
          if (channel is Map && channel['channel'] is num)
            CheckedChannel(
              (channel['channel'] as num).toInt(),
              channel['silent'] == true,
              [
                if (channel['findings'] case final List findings)
                  for (final finding in findings) ?CheckFinding.read(finding),
              ],
            ),
      ],
      (value['checked_seconds'] as num? ?? 0).toDouble(),
      (value['take_seconds'] as num? ?? 0).toDouble(),
    );
  }
}

String checkNumber(double value) =>
    value.toStringAsFixed(value == value.roundToDouble() ? 0 : 1);
String checkDb(double value) => '${checkNumber(value).replaceFirst('-', '−')} dB';
String checkHz(double hz) => hz >= 1000
    ? '${(hz / 1000).toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '')} kHz'
    : '${hz.round()} Hz';

/// One value that a suggestion sets on a channel.
typedef FixValue = ({String field, Object value});

/// Whether the mixer can take a suggestion.
sealed class FixView {
  const FixView();
}

/// The values of the channel are still read.
class FixWaits extends FixView {
  const FixWaits();
}

/// The channel has this already, or more of it.
class FixIsSet extends FixView {
  const FixIsSet();
}

class FixBlocked extends FixView {
  final String reason;
  const FixBlocked(this.reason);
}

class FixReady extends FixView {
  final List<FixValue> values;
  const FixReady(this.values);
}

/// What was there before a suggestion was set, in the order it was set.
typedef FixReceipt = ({
  /// A connection of the mixer. After it nobody knows who changed what.
  int session,
  int channel,
  List<({String field, Object before, Object after})> values,
});

/// Sets suggestions on the connected mixer.
abstract interface class ChannelFixStore implements Listenable {
  /// Reads these channels before the others. An empty list ends it.
  void readForFixes(List<int> channels);
  FixView fixView(int channel, List<CheckFilter> filters);

  /// Null for a channel without a gain in dB.
  FixView? gainFix(int channel, double lowerBy);
  FixView unmuteFix(int channel);

  /// Sets all of it, or puts back what was set and tells why not. With an
  /// error, the receipt has what could not be put back.
  Future<({FixReceipt? receipt, String? error})> applyFix(
    int channel,
    List<FixValue> values,
  );

  /// What somebody changed since stays. The receipt that is [left] has the
  /// values the mixer did not take back, to try again.
  Future<({String? error, FixReceipt? left})> undoFix(FixReceipt receipt);
}
