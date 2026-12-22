import 'package:flutter/foundation.dart' show listEquals;

import '../engine.dart' show AudioSpectrumFrame;

bool _sameAnalyzer(AudioSpectrumFrame a, AudioSpectrumFrame b) =>
    a.ch == b.ch &&
    a.source == b.source &&
    a.position == b.position &&
    a.epoch == b.epoch &&
    listEquals(a.bandEdgesHz, b.bandEdgesHz);

/// Bounded history of measured spectra, newest first. Only the visible
/// spectrograph retains frames. A gap or a source change starts a new trace.
class AudioSpectrumHistory {
  static const capacity = 64;
  final List<AudioSpectrumFrame> rows;

  const AudioSpectrumHistory.empty() : rows = const [];
  AudioSpectrumHistory._(Iterable<AudioSpectrumFrame> frames)
      : rows = List.unmodifiable(frames);

  AudioSpectrumHistory include(AudioSpectrumFrame? frame) {
    if (frame == null || !frame.isFresh) {
      return const AudioSpectrumHistory.empty();
    }
    final last = rows.firstOrNull;
    if (identical(last, frame)) return this;
    if (last != null && _sameAnalyzer(last, frame)) {
      final gap = frame.receivedAt.difference(last.receivedAt);
      if (gap.isNegative || gap == Duration.zero) return this;
      if (gap < AudioSpectrumFrame.expiry) {
        return AudioSpectrumHistory._([frame, ...rows.take(capacity - 1)]);
      }
    }
    return AudioSpectrumHistory._([frame]);
  }
}

/// Immutable measured-dB peak hold. Demo magnitudes never enter this snapshot.
/// The source frame supplies provenance and exact band geometry, not timing.
class AudioSpectrumPeaks {
  /// Hold times on offer: off, 1 to 8 seconds, or until a reset.
  static const untilReset = -1;
  static const holdSeconds = [0, 1, 2, 3, 4, 5, 6, 7, 8, untilReset];

  final AudioSpectrumFrame? _geometry;
  final List<double> binsDb;
  final List<DateTime> _reached;

  const AudioSpectrumPeaks.empty()
      : _geometry = null,
        binsDb = const [],
        _reached = const [];

  AudioSpectrumPeaks._(
      AudioSpectrumFrame frame, List<double> peaks, this._reached)
      : _geometry = frame,
        binsDb = List.unmodifiable(peaks);

  bool matches(AudioSpectrumFrame frame) {
    final geometry = _geometry;
    return geometry != null && _sameAnalyzer(geometry, frame);
  }

  /// Keep the highest level of each band for [seconds], then follow the
  /// measurement again.
  AudioSpectrumPeaks include(AudioSpectrumFrame frame,
      {int seconds = untilReset}) {
    if (seconds == 0) return const AudioSpectrumPeaks.empty();
    if (!matches(frame)) {
      return AudioSpectrumPeaks._(frame, frame.binsDb,
          List.filled(frame.binsDb.length, frame.receivedAt));
    }
    var changed = false;
    final peaks = List<double>.of(binsDb);
    final reached = List<DateTime>.of(_reached);
    for (var i = 0; i < peaks.length; i++) {
      final level = frame.binsDb[i];
      final expired = seconds != untilReset &&
          frame.receivedAt.difference(reached[i]).inMilliseconds >=
              seconds * 1000;
      if (level > peaks[i] ||
          seconds != untilReset && level == peaks[i] ||
          expired) {
        peaks[i] = level;
        reached[i] = frame.receivedAt;
        changed = true;
      }
    }
    return changed ? AudioSpectrumPeaks._(frame, peaks, reached) : this;
  }
}
