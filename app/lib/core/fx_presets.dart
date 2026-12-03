import 'package:flutter/foundation.dart';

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
        parameters.length > 30) {
      throw const FormatException('Invalid FX preset values.');
    }
    final values = <String, double>{};
    for (final entry in parameters.entries) {
      if (entry.key is! String ||
          !RegExp(r'^[a-z][a-z0-9_]{0,63}$').hasMatch(entry.key as String) ||
          entry.value is! num ||
          !(entry.value as num).isFinite) {
        throw const FormatException('Invalid FX preset parameter.');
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
      throw const FormatException('Invalid FX preset.');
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

class FxPresetTarget {
  final String driver;
  final int session;
  final int accessEpoch;
  final List<DestinationControlVm> controls;
  FxPresetTarget(
    this.driver,
    this.session,
    this.accessEpoch,
    List<DestinationControlVm> controls,
  ) : controls = List.unmodifiable(controls);
  String get target => controls.first.target;
}

abstract interface class FxPresetStore implements Listenable {
  FxPresetTarget? captureFxPresetTarget(String target);
  String? fxPresetTargetError(FxPresetTarget target);
  String? fxPresetCaptureError(FxPresetTarget target);
  String? resetFxError(FxPresetTarget target);
  Future<String?> resetFx(FxPresetTarget target);
  Future<List<FxPreset>> loadFxPresets(FxPresetTarget target);
  Future<String?> saveFxPreset(FxPresetTarget target, String name);
  Future<String?> renameFxPreset(FxPresetTarget target, String id, String name);
  Future<String?> deleteFxPreset(FxPresetTarget target, String id);
  String? copyFxPreset(FxPresetTarget target);
  bool canPasteFxPreset(FxPresetTarget target);
  Future<String?> recallFxPreset(FxPresetTarget target, FxPreset preset);
  Future<String?> pasteFxPreset(FxPresetTarget target);
}
