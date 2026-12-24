import 'channel_clipboard.dart';
import 'channel_preset.dart';
import 'preset_list.dart';

export 'channel_clipboard.dart'
    show ChannelProcessingTarget, ChannelProcessingPaste;
export 'channel_preset.dart';
export 'processor_presets.dart' show ProcessorPresetResult;

final class ChannelPresetMenu {
  final ChannelProcessingTarget target;
  final Set<ChannelSegment> segments;
  ChannelPresetMenu(this.target, Set<ChannelSegment> segments)
    : segments = Set.unmodifiable(segments);
}

abstract interface class ChannelPresetStore implements ChannelClipboardStore {
  Future<ChannelPresetMenu> openChannelPresets(ChannelProcessingTarget target);
  bool channelPresetsCurrent(ChannelPresetMenu menu);
  bool channelPresetReviewCurrent(ChannelProcessingPaste proposal);
  Future<PresetList<SavedChannelPreset>> channelPresets(ChannelPresetMenu menu);
  Future<void> saveChannelPreset(
    ChannelPresetMenu menu,
    String name,
    Set<ChannelSegment> segments,
  );
  Future<void> renameChannelPreset(
    ChannelPresetMenu menu,
    SavedChannelPreset item,
    String name,
  );
  Future<void> deleteChannelPreset(
    ChannelPresetMenu menu,
    SavedChannelPreset item,
  );
  Future<ChannelProcessingPaste> prepareChannelPreset(
    ChannelPresetMenu menu,
    SavedChannelPreset item,
    Set<ChannelSegment> segments,
  );
  void closeChannelPresets(ChannelPresetMenu menu);
}
