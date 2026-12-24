import 'mix_copy.dart';
import 'monitor_preset.dart';
import 'preset_list.dart';

/// Local entries are portable. Only a fresh review for the active mix
/// authorizes recall through the shared, stoppable mix copy operation.
abstract interface class MonitorPresetStore implements MixCopyStore {
  bool monitorPresetsCurrent(MixCopyMenu menu);
  Future<PresetList<SavedMonitorPreset>> monitorPresets(MixCopyMenu menu);
  Future<void> saveMonitorPreset(MixCopyMenu menu, String name);
  Future<MonitorPresetFile?> pickMonitorPreset(MixCopyMenu menu);
  Future<void> importMonitorPreset(
    MixCopyMenu menu,
    List<SavedMonitorPreset> displayed,
    MonitorPresetFile file,
    String name,
  );
  Future<void> exportMonitorPreset(
    MixCopyMenu menu,
    List<SavedMonitorPreset> displayed,
    SavedMonitorPreset item,
  );
  Future<void> renameMonitorPreset(
    MixCopyMenu menu,
    SavedMonitorPreset item,
    String name,
  );
  Future<void> deleteMonitorPreset(MixCopyMenu menu, SavedMonitorPreset item);
  Future<MixCopyPreview> previewMonitorPreset(
    MixCopyMenu menu,
    SavedMonitorPreset item,
  );
}
