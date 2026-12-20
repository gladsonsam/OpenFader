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
  final AudioSpectrumFrame? _geometry;
  final List<double> binsDb;

  const AudioSpectrumPeaks.empty()
      : _geometry = null,
        binsDb = const [];

  AudioSpectrumPeaks._(AudioSpectrumFrame frame, List<double> peaks)
      : _geometry = frame,
        binsDb = List.unmodifiable(peaks);

  bool matches(AudioSpectrumFrame frame) {
    final geometry = _geometry;
    return geometry != null && _sameAnalyzer(geometry, frame);
  }

  /// Hold each band indefinitely until a higher measurement or a store reset.
  AudioSpectrumPeaks include(AudioSpectrumFrame frame) {
    if (!matches(frame)) return AudioSpectrumPeaks._(frame, frame.binsDb);
    var changed = false;
    final peaks = List<double>.of(binsDb);
    for (var i = 0; i < peaks.length; i++) {
      if (frame.binsDb[i] > peaks[i]) {
        peaks[i] = frame.binsDb[i];
        changed = true;
      }
    }
    return changed ? AudioSpectrumPeaks._(frame, peaks) : this;
  }
}
