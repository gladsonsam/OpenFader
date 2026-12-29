import 'package:flutter/foundation.dart';

import 'output_meters.dart';
import 'destination_controls.dart';
import 'output_presets.dart';
import 'preset_list.dart';
import 'processor_presets.dart';

/// A single output can expose a strip EQ and a destination graphic EQ.
/// The provider decides which one is active from confirmed mixer state.
enum OutputEqKind { parametric, graphic }

typedef OutputEqSelector = ({
  DestinationControlVm control,
  OutputEqKind? active,
});

/// One captured mode or gain. The next move may advance only the previous
/// move's independently confirmed descriptor.
typedef OutputEqEdit = Future<String?> Function(double value);

/// Destination DSP is independent of input-strip indices and send-slot counts.
/// Providers supply the output inventory, processor surfaces and value domains.
abstract class OutputProcessingStore extends ChangeNotifier
    implements KeyListenStore {
  int get controlAccessEpoch => 0;

  /// Frozen output block, independent of input-channel preset targets.
  OutputPresetTarget? captureOutputPresetTarget(String surface);
  String? outputPresetTargetError(OutputPresetTarget target);
  Future<PresetList<ProcessorPreset>> loadOutputPresets(OutputPresetTarget target);
  Future<String?> saveOutputPreset(OutputPresetTarget target, String name);
  Future<String?> renameOutputPreset(
    OutputPresetTarget target,
    String id,
    String name,
  );
  Future<String?> deleteOutputPreset(OutputPresetTarget target, String id);
  String? copyOutputProcessor(OutputPresetTarget target);
  bool get hasOutputProcessorClipboard;

  /// Null id pastes the immutable in-memory processor clipboard.
  /// Acceptance without independent mixer readback is reported as unconfirmed.
  Future<ProcessorPresetResult> recallOutputPreset(
    OutputPresetTarget target,
    String? id,
  );

  /// Applies every advertised GEQ gain, leaving all other fields unchanged.
  /// The captured block and output selection must still be current.
  Future<ProcessorPresetResult> applyOutputGeqDraft(
    OutputPresetTarget target,
    Map<String, double> gains,
  );
  OutputPresetTarget? captureOutputGeqDraftTarget();
  String? outputGeqDraftTargetError(OutputPresetTarget target);

  /// Stops before the next dispatch; an in-flight write can still complete.
  void cancelOutputPresetRecall();
  Map<String, String> get outputTargets;
  ValueListenable<OutputMeterVm> outputMeterFor(String target);

  /// Whether the mixer reports a level for this output.
  bool outputIsMetered(String target);

  /// The summed EQ curve of an output in dB, on the frequencies of the channel
  /// EQ graph. Null when the mixer does not tell enough to draw it.
  List<double>? outputEqResponse(String target);
  List<DestinationControlVm> get outputProcessingControls;
  String? get outputProcessingTarget;
  OutputEqSelector? get outputEqSelector;
  /// The edit of a graphic EQ band goes on after another output is opened.
  OutputEqEdit? captureOutputEqEdit(DestinationControlVm control);

  /// Tells about an edit whose page is closed.
  void reportOutputEdit(String message);
  void openOutputProcessing(String target);
  @override
  bool destinationControlIsCurrent(DestinationControlVm control);
  Future<String?> setDestinationControl(
    DestinationControlVm control,
    double value,
  );
}
