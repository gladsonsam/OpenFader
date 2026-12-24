import 'package:flutter/foundation.dart';

import 'channel_name.dart';
import 'processor_presets.dart';

/// Bounded channel DSP scope. This deliberately excludes identity, trim,
/// polarity, preamps/48V, sources, levels, pan, sends and assignments.
/// Enable flags belong to channel processing, but never to processor presets.
bool channelProcessingField(String field) =>
    const [
      ProcessorPresetKind.eq,
      ProcessorPresetKind.gate,
      ProcessorPresetKind.compressor,
    ].any((k) => processorPresetField(k, field)) ||
    const {
      'eq_on',
      'hpf_on',
      'gate_on',
      'gate_filter_on',
      'comp_on',
      'comp_filter_on',
    }.contains(field) ||
    RegExp(r'^eq[1-9]\d*_on$').hasMatch(field);

const channelProcessingScope =
    'Copies available EQ, high-pass, gate and compressor settings, including on/off switches.';
const channelProcessingExclusions =
    'Preamp, routing, channel identity and mix stay unchanged.';

/// Captured once when the footer opens. Navigation never substitutes a channel.
class ChannelProcessingTarget {
  final ChannelNameTarget identity;
  final List<ProcessorPresetTarget> blocks;
  ChannelProcessingTarget(this.identity, List<ProcessorPresetTarget> blocks)
      : blocks = List.unmodifiable(blocks);
}

typedef ProcessingChange = ({String label, String? before, String? after});
typedef ProcessingChanges = ({
  String target,
  bool shared,
  List<ProcessingChange> rows,
});

/// Opaque, store-owned proposal. Its destination block and clipboard are frozen
/// before confirmation. Reusing a proposal is rejected even after a failure.
class ChannelProcessingPaste {
  final String source, destination;
  final List<ProcessingChanges> groups;
  final bool inactive;

  /// Processors with another model, whose settings are not known.
  final List<String> leftOut;
  ChannelProcessingPaste(this.source, this.destination,
      {required List<ProcessingChanges> groups,
      required this.inactive,
      List<String> leftOut = const []})
      : groups = List.unmodifiable(groups),
        leftOut = List.unmodifiable(leftOut);

  int get settings => groups.fold(0, (sum, group) => sum + group.rows.length);

  String get status {
    final text = switch (settings) {
      0 => 'No changes',
      1 => '1 change confirmed',
      _ => '$settings changes confirmed',
    };
    return [
      text,
      if (inactive) 'Inactive settings unchanged',
      if (leftOut.isNotEmpty) '${leftOut.join(', ')} left out',
    ].join(' · ');
  }
}

abstract class ChannelClipboardStore implements Listenable {
  ChannelProcessingTarget? captureChannelProcessingTarget(
    ChannelNameTarget target,
  );
  String? channelProcessingError(
    ChannelProcessingTarget target, {
    bool paste = false,
  });

  /// Whether something was copied that a channel like this one can take.
  bool channelProcessingCopied(ChannelProcessingTarget target);
  Future<String?> copyChannelProcessing(ChannelProcessingTarget target);
  Future<ChannelProcessingPaste> prepareChannelProcessingPaste(
    ChannelProcessingTarget target,
  );
  Future<ProcessorPresetResult> pasteChannelProcessing(
    ChannelProcessingPaste proposal,
  );
  void cancelChannelProcessing();
}
