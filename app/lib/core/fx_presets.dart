import 'destination_controls.dart';

/// Values belong only to this provider's algorithm schema. No bank words,
/// routing, mute or simulation defaults are part of a preset.
class FxPresetValues {
  final int algorithm;
  final Map<String, double> parameters;
  FxPresetValues(this.algorithm, Map<String, double> parameters)
    : parameters = Map.unmodifiable(parameters);
  Map<String, dynamic> toJson() => {
    'algorithm': algorithm,
    'parameters': parameters,
  };
  factory FxPresetValues.fromJson(Map<String, dynamic> json) {
    final algorithm = json['algorithm'];
    final parameters = json['parameters'];
    if (json.length != 2 ||
        algorithm is! int ||
        algorithm < 0 ||
        parameters is! Map ||
        parameters.isEmpty ||
        parameters.length > 64) {
      throw const FormatException('This FX preset cannot be read.');
    }
    final values = <String, double>{};
    for (final entry in parameters.entries) {
      if (entry.key is! String ||
          !RegExp(r'^[a-z][a-z0-9_]{0,63}$').hasMatch(entry.key as String) ||
          entry.value is! num ||
          !(entry.value as num).isFinite) {
        throw const FormatException('This FX preset cannot be read.');
      }
      values[entry.key as String] = (entry.value as num).toDouble();
    }
    return FxPresetValues(algorithm, values);
  }
}

class FxPreset {
  final String id;
  final String name;
  final String driver;
  final FxPresetValues values;
  final bool factory;
  const FxPreset({
    required this.id,
    required this.name,
    required this.driver,
    required this.values,
    this.factory = false,
  });
  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'driver': driver,
    'values': values.toJson(),
  };
  factory FxPreset.fromJson(
    Map<String, dynamic> json, {
    bool factory = false,
    String? provider,
  }) {
    final id = json['id'];
    final name = json['name'];
    final driver = provider ?? json['driver'];
    if (id is! String ||
        id.isEmpty ||
        id.length > 128 ||
        name is! String ||
        fxPresetNameError(name) != null ||
        driver is! String ||
        driver.isEmpty ||
        driver.length > 64 ||
        json['values'] is! Map<String, dynamic>) {
      throw const FormatException('This FX preset cannot be read.');
    }
    return FxPreset(
      id: id,
      name: name,
      driver: driver,
      values: FxPresetValues.fromJson(json['values'] as Map<String, dynamic>),
      factory: factory,
    );
  }
}

String? fxPresetNameError(String name) =>
    name.trim().isEmpty ||
        name.trim().length > 64 ||
        RegExp(r'[\x00-\x1f\x7f]').hasMatch(name)
    ? 'Use a name of 1–64 characters.'
    : null;

/// A numbered slot as the user saw it. [effect] is the provider's stable
/// number for the algorithm and [fields] the parameters a preset stores.
typedef FxPresetSlot = ({
  String target,
  int epoch,
  int slot,
  String algorithm,
  int effect,
  Object? guard, // null where the mixer keeps no revisions
  Map<String, double> params,
  List<String> fields,
});

class FxPresetTarget {
  final String driver;
  final int session;
  final int accessEpoch;
  final List<DestinationControlVm> controls;
  final FxPresetSlot? slot;
  FxPresetTarget(
    this.driver,
    this.session,
    this.accessEpoch,
    List<DestinationControlVm> controls,
  ) : controls = List.unmodifiable(controls),
      slot = null;
  FxPresetTarget.numbered(
    this.driver,
    this.session,
    this.accessEpoch,
    FxPresetSlot this.slot,
  ) : controls = const [];

  String get target => slot?.target ?? controls.first.target;
  int get epoch => slot?.epoch ?? controls.first.epoch;

  /// Without revisions the mixer gives no default values either.
  bool get canReset => slot == null || slot!.guard != null;

  /// What the engine compares with the mixer before it writes.
  List<Object?> get guard => switch (slot) {
    final slot? => [
      {
        'slot': slot.slot,
        'algorithm': slot.algorithm,
        'guard': ?slot.guard,
        'expected': slot.params,
      },
    ],
    null => [for (final row in controls) row.descriptor],
  };
}
