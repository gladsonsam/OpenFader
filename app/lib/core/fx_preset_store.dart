import 'package:flutter/foundation.dart';

import 'fx_presets.dart';
import 'preset_list.dart';

abstract interface class FxPresetStore implements Listenable {
  FxPresetTarget? captureFxPresetTarget(String target);
  String? fxPresetTargetError(FxPresetTarget target);
  String? fxPresetCaptureError(FxPresetTarget target);
  String? resetFxError(FxPresetTarget target);
  Future<String?> resetFx(FxPresetTarget target);
  Future<PresetList<FxPreset>> loadFxPresets(FxPresetTarget target);
  Future<String?> saveFxPreset(FxPresetTarget target, String name);
  Future<String?> renameFxPreset(FxPresetTarget target, String id, String name);
  Future<String?> deleteFxPreset(FxPresetTarget target, String id);
  String? copyFxPreset(FxPresetTarget target);
  bool canPasteFxPreset(FxPresetTarget target);
  Future<String?> recallFxPreset(FxPresetTarget target, FxPreset preset);
  Future<String?> pasteFxPreset(FxPresetTarget target);
}
