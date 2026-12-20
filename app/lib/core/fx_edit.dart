import 'dart:typed_data';

/// A slot revision covers algorithm changes, even when a peer restores the
/// original algorithm. Each control also has its own revision and raw value.
typedef FxAlgorithm = ({
  String driver,
  int epoch,
  int generation,
  int slot,
  String name,
  int revision,
});

typedef FxParameter = ({
  FxAlgorithm algorithm,
  String id,
  int revision,
  double value,
});

typedef FxPair = ({FxParameter other, int scopeRevision});
typedef FxEditResult = ({FxParameter? applied, FxPair? paired, String? error});

Map<String, Object> fxPairGuard(FxPair pair) => {
      'id': pair.other.id,
      'expected': pair.other.value,
      'param_revision': pair.other.revision,
      'scope_revision': pair.scopeRevision,
    };

// Both the provider readback and the normalized command are wire f32s.
double fxWireValue(double value) => Float32List.fromList([value]).first;
