import 'package:flutter/foundation.dart';

import 'recorder_error.dart';

/// The live inserts of the audio host: inputs that go through their plugins
/// to an output of the same interface. Every field is checked when it is read.

String? _sentence(Object? value) => value is String && value.trim().isNotEmpty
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

  /// What it had when this was read. It changes without a new [LiveInsert].
  final double level;

  /// Its channels on the mixer hear the output instead of their own input.
  final bool onMixer;
  const LiveInsert({
    required this.input,
    required this.output,
    required this.on,
    required this.muted,
    required this.plugins,
    required this.pluginDelay,
    required this.level,
    this.onMixer = false,
  });

  static LiveInsert? read(Object? value, [Object? mixer]) {
    if (value is! Map) return null;
    final input = value['input'], output = value['output'];
    if (input is! int || output is! int || input < 0 || output < 0) return null;
    final level = value['level_db'];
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
      onMixer: mixer is List && mixer.contains(input),
    );
  }

  /// The level has its own listener.
  @override
  bool operator ==(Object other) =>
      other is LiveInsert &&
      other.input == input &&
      other.output == output &&
      other.on == on &&
      other.muted == muted &&
      other.plugins == plugins &&
      other.pluginDelay == pluginDelay &&
      other.onMixer == onMixer;
  @override
  int get hashCode =>
      Object.hash(input, output, on, muted, plugins, pluginDelay, onMixer);
}

/// How long the sound of one input takes to its output, in milliseconds.
@immutable
class LiveDelay {
  /// Of the converters. Null where the interface does not tell.
  final double? device;
  final double computer, plugins;
  const LiveDelay({
    required this.device,
    required this.computer,
    required this.plugins,
  });
  double get total => (device ?? 0) + computer + plugins;

  /// From here on a player hears it.
  static const long = 10.0;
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

  /// The channels of the mixer can be switched to the output and back.
  final bool byMixer;
  final int sampleRate, delay;

  /// Of the interface itself, in samples. 0 is unknown.
  final int inputDelay, outputDelay;
  final List<LiveInsert> inserts;
  const LiveInsertState({
    this.available = false,
    this.reason,
    this.pending = false,
    this.error,
    this.byMixer = false,
    this.sampleRate = 0,
    this.delay = 0,
    this.inputDelay = 0,
    this.outputDelay = 0,
    this.inserts = const [],
  });

  static LiveInsertState? read(Object? value) {
    if (value is! Map || value['available'] is! bool) return null;
    final returns = value['returns'], mixer = value['mixer'];
    final routed = mixer is Map ? mixer['inputs'] : null;
    return LiveInsertState(
      available: value['available'] == true,
      reason: _sentence(value['reason']),
      pending: value['pending'] == true,
      error:
          _sentence(mixer is Map ? mixer['error'] : null) ??
          _sentence(value['error']),
      byMixer: mixer is Map && mixer['available'] == true,
      sampleRate: _frames(value['sample_rate']),
      delay: _frames(value['delay_frames']),
      inputDelay: _frames(value['input_frames']),
      outputDelay: _frames(value['output_frames']),
      inserts: [
        if (returns is List)
          for (final entry in returns) ?LiveInsert.read(entry, routed),
      ],
    );
  }

  LiveInsert? on(int input) =>
      inserts.where((insert) => insert.input == input).firstOrNull;

  /// Null before it is known.
  LiveDelay? delayOf(LiveInsert insert) {
    if (sampleRate == 0) return null;
    double ms(int frames) => frames * 1000 / sampleRate;
    return LiveDelay(
      device: inputDelay == 0 || outputDelay == 0
          ? null
          : ms(inputDelay + outputDelay),
      computer: ms(delay),
      plugins: ms(insert.pluginDelay),
    );
  }

  /// One is on, being turned on, or nobody knows.
  bool get active => pending || inserts.any((insert) => insert.on);

  /// Those that stopped by themselves.
  Iterable<LiveInsert> get ended => inserts.where((insert) => !insert.on);

  @override
  bool operator ==(Object other) =>
      other is LiveInsertState &&
      other.available == available &&
      other.reason == reason &&
      other.pending == pending &&
      other.error == error &&
      other.byMixer == byMixer &&
      other.sampleRate == sampleRate &&
      other.delay == delay &&
      other.inputDelay == inputDelay &&
      other.outputDelay == outputDelay &&
      listEquals(other.inserts, inserts);
  @override
  int get hashCode => Object.hash(
    available,
    reason,
    pending,
    error,
    byMixer,
    sampleRate,
    delay,
    inputDelay,
    outputDelay,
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

  /// The same as [active], for the key that stops them.
  ValueListenable<bool> get live;

  /// Some stopped by themselves and nobody has taken note of it yet.
  ValueListenable<bool> get ended;

  /// This app waits for [input] to come on.
  bool isStarting(int input);

  /// Null when none is selected.
  InsertInterface? get device;

  ValueListenable<double> levelOf(int input);

  /// Why the last level was not taken.
  ValueListenable<String?> get refused;

  /// Turns on inputs, each at its output in [outputs]. Call it only right
  /// after a person has said yes to exactly these. All come on, or none.
  Future<void> turnOn(
    InsertInterface device,
    Map<int, int> outputs,
    double level,
  );

  /// The same with the outputs that the mixer has for [inputs]. It switches
  /// their channels to them, and back when they are turned off or stop.
  Future<void> turnOnMixer(InsertInterface device, List<int> inputs);

  /// Also removes the note of one that ended.
  Future<void> turnOff(int input);

  /// Removes the notes of all that ended.
  Future<void> dismiss();

  /// [done] ends a movement.
  void setLevel(int input, double level, {required bool done});

  /// Waits for nothing else and may be called at any time, again and again.
  Future<void> allOff();
}
