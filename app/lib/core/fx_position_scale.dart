import 'xair_fx_display.dart';

/// Discrete, provider-defined mapping from an FX value to its display units.
abstract interface class FxPositionScale {
  double get min;
  double get max;
  int get steps;
  String get unit;
  int position(double normalized);
  double display(int position);
  double entry(double value);
  String entryText(int position);
  String text(int position);
  FxTapSequence? startTapping();
}

/// One provider's tap history for one advertised control. A null result
/// records a beat without requesting a parameter write.
abstract interface class FxTapSequence {
  double? tap(int elapsedMilliseconds);
}

FxPositionScale? fxPositionScale(String driver, Map? metadata) =>
    switch (driver) {
      'xair' => XairHallScale.fromMetadata(metadata),
      _ => null,
    };
