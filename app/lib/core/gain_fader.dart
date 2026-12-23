import 'package:flutter/foundation.dart' show ValueListenable;

import 'channel_views.dart' show ParameterStep;

/// Confirmed preamp dB. The widget owns the finger position until release.
typedef GainFaderState = ({
  double? db,
  ParameterStep? step,
  String? reason,
  bool pending,
});

/// Single-use edit bound to the physical source seen at touch down.
/// A successful release means queued or unchanged, never proof of a write.
typedef GainFaderEdit = ({
  double db,
  ParameterStep step,
  bool Function(double db) release,
  void Function() cancel,
});

abstract interface class GainFaderStore {
  bool get gainFadersAvailable;

  /// Whether this mixer can show its gains on the faders at all.
  bool get gainFadersOffered;
  Object? get gainFaderContext;
  bool gainFaderApplies(int ch);
  Map<String, dynamic>? gainPresentationFor(int ch);
  ValueListenable<GainFaderState> gainFaderOf(int ch);
  void setGainFadersActive(bool active);
  GainFaderEdit? beginGainFader(int ch);
  void cancelGainFaders();
}
