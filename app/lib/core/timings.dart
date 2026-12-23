import 'dart:developer';

import 'package:flutter/scheduler.dart';

/// Launch steps and frame times, for a build made with
/// `--dart-define=OPENFADER_TIMINGS=true`. Other builds hold none of it.
///
/// Each step prints `openfader-mark <name> <milliseconds since 1970>` and adds
/// an instant event with the same name to the timeline. Frames print
/// `openfader-frames <build>/<raster> ...` in microseconds, about once a second,
/// and then `openfader-painted <what>=<times> ...` for what [painted] counted.
abstract final class Timings {
  static const enabled = bool.fromEnvironment('OPENFADER_TIMINGS');
  static final _seen = <String>{};

  static void mark(String name, {bool again = false}) {
    if (!enabled || !_seen.add(name) && !again) return;
    Timeline.instantSync('openfader-mark $name');
    // ignore: avoid_print
    print('openfader-mark $name ${DateTime.now().millisecondsSinceEpoch}');
  }

  /// Marks the end of the next frame, when what was just built is drawn.
  static void markFrame(String name) {
    if (!enabled || _seen.contains(name)) return;
    SchedulerBinding.instance.addPostFrameCallback((_) => mark(name));
  }

  static final _painted = <String, int>{};

  static void painted(String what) {
    if (enabled) _painted[what] = (_painted[what] ?? 0) + 1;
  }

  static void watchFrames() {
    if (!enabled) return;
    SchedulerBinding.instance.addTimingsCallback((frames) {
      final line = [
        for (final f in frames)
          '${f.buildDuration.inMicroseconds}/${f.rasterDuration.inMicroseconds}',
      ].join(' ');
      // ignore: avoid_print
      print('openfader-frames $line');
      final painted = _painted.entries.map((e) => '${e.key}=${e.value}');
      // ignore: avoid_print
      print('openfader-painted ${painted.join(' ')}');
      _painted.clear();
    });
  }
}
