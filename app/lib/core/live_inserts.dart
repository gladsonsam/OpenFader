import 'package:flutter/foundation.dart';

import 'recorder_error.dart';

/// The live inserts of the audio host: inputs that go through their plugins
/// to an output of the same interface. Every field is checked when it is read.

String? _sentence(Object? value) =>
    value is String && value.trim().isNotEmpty
    ? pluginError(value, fallback: 'The live inserts are not available.')
    : null;

int _frames(Object? value) =>
    value is num && value.isFinite && value > 0 ? value.toInt() : 0;

enum InsertPlugins { none, waiting, active }

/// One input that is on, or that ended for a reason.
@immutable
class LiveInsert {
  /// Counted from 0.
  final int input, output;
  final bool on;

  /// Why it ended. Null while it is on.
  final String? muted;

  /// Null when the host says something this app does not know.
  final InsertPlugins? plugins;
  final int pluginDelay;

  /// What it had when this was read. They change without a new [LiveInsert].
  final double level, peak;
  const LiveInsert({
    required this.input,
    required this.output,
    required this.on,
    required this.muted,
    required this.plugins,
    required this.pluginDelay,
    required this.level,
    required this.peak,
  });

  static LiveInsert? read(Object? value) {
    if (value is! Map) return null;
    final input = value['input'], output = value['output'];
    if (input is! int || output is! int || input < 0 || output < 0) return null;
    final level = value['level_db'], peak = value['peak'];
    return LiveInsert(
      input: input,
      output: output,
      on: value['armed'] == true,
      muted: _sentence(value['muted']),
      plugins: InsertPlugins.values.asNameMap()[value['plugins']],
      pluginDelay: _frames(value['plugin_delay_frames']),
      level: level is num && level.isFinite
          ? level.toDouble().clamp(LiveInserts.lowest, 0.0)
          : LiveInserts.lowest,
      peak: peak is num && peak.isFinite && peak > 0
          ? peak.toDouble().clamp(0.0, 1.0)
          : 0,
    );
  }

  /// Level and peak have their own listeners.
  @override
  bool operator ==(Object other) =>
      other is LiveInsert &&
      other.input == input &&
      other.output == output &&
      other.on == on &&
      other.muted == muted &&
      other.plugins == plugins &&
      other.pluginDelay == pluginDelay;
  @override
  int get hashCode =>
      Object.hash(input, output, on, muted, plugins, pluginDelay);
}

@immutable
class LiveInsertState {
  /// One could be turned on now, or [reason] says why not.
  final bool available;
  final String? reason;

  /// One is being turned on, or the host cannot tell whether one is on.
  final bool pending;

  /// Why all of them ended.
  final String? error;
  final int sampleRate, delay;
  final List<LiveInsert> inserts;
  const LiveInsertState({
    this.available = false,
    this.reason,
    this.pending = false,
    this.error,
    this.sampleRate = 0,
    this.delay = 0,
    this.inserts = const [],
  });

  static LiveInsertState? read(Object? value) {
    if (value is! Map || value['available'] is! bool) return null;
    final returns = value['returns'];
    return LiveInsertState(
      available: value['available'] == true,
      reason: _sentence(value['reason']),
      pending: value['pending'] == true,
      error: _sentence(value['error']),
      sampleRate: _frames(value['sample_rate']),
      delay: _frames(value['delay_frames']),
      inserts: [
        if (returns is List)
          for (final entry in returns) ?LiveInsert.read(entry),
      ],
    );
  }

  LiveInsert? on(int input) =>
      inserts.where((insert) => insert.input == input).firstOrNull;

  /// The delay that [insert] adds in milliseconds. Null before it is known.
  double? delayOf(LiveInsert insert) =>
      sampleRate == 0 ? null : (delay + insert.pluginDelay) * 1000 / sampleRate;

  @override
  bool operator ==(Object other) =>
      other is LiveInsertState &&
      other.available == available &&
      other.reason == reason &&
      other.pending == pending &&
      other.error == error &&
      other.sampleRate == sampleRate &&
      other.delay == delay &&
      listEquals(other.inserts, inserts);
  @override
  int get hashCode => Object.hash(
    available,
    reason,
    pending,
    error,
    sampleRate,
    delay,
    Object.hashAll(inserts),
  );
}

/// The interface that the inputs come from.
typedef InsertInterface = ({String id, String name, int outputs});

/// What the screens need for live inserts. Changes complete when the host has
/// made them and throw a `PluginFailure` when it has not. Nothing here turns
/// one on without being asked, and nothing remembers that one was on.
abstract class LiveInserts extends ChangeNotifier {
  /// In dB.
  static const lowest = -60.0, startLevel = -20.0;

  /// Null while nothing may or can be shown.
  LiveInsertState? get state;

  /// At least one is on or starting, or it is not certain that none is.
  bool get active;

  /// True as well while one that was muted waits for an answer.
  ValueListenable<bool> get live;

  /// This app waits for [input] to come on.
  bool isStarting(int input);

  /// Null when none is selected.
  InsertInterface? get device;

  ValueListenable<double> levelOf(int input);

  /// Linear, 0 to 1.
  ValueListenable<double> peakOf(int input);

  /// Why the last level was not taken.
  ValueListenable<String?> get refused;

  /// Turns on inputs, each at its output in [outputs]. Call it only right
  /// after a person has said yes to exactly these. All come on, or none.
  Future<void> turnOn(
    InsertInterface device,
    Map<int, int> outputs,
    double level,
  );

  /// Also removes the note of one that ended.
  Future<void> turnOff(int input);

  /// [done] ends a movement.
  void setLevel(int input, double level, {required bool done});

  /// Waits for nothing else and may be called at any time, again and again.
  Future<void> allOff();
}
