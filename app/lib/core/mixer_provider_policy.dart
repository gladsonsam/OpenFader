import 'dart:convert';

import 'channel_views.dart';
import 'destination_controls.dart';
import 'output_processing.dart';
import 'processor_presets.dart' show ProcessorPresetKind;

typedef ProviderSourceMode = ({
  String target,
  String group,
  String port,
  int mode
});
typedef ProviderSourceSetting = ({
  String target,
  String group,
  String port,
  String value
});
typedef ProviderCompensatedInput = ({
  String label,
  bool independentHead,
  bool phantomOff,
});
typedef ProviderDelayUnit = ({String label, int precision});
typedef ProviderMonitorProcessor = ({
  String surface,
  String control,
  double send,
  bool? Function(Map guard) local,
});
enum EffectSound { reverb, delay }

typedef ProviderEffectSlot = ({int slot, String target, String type});

/// An effect that a channel can be sent to, by the destination of that send.
typedef ProviderEffect = ({String send, EffectSound sound});
typedef ProviderMeterPort = ({String group, String label, bool? stereo});
typedef ProviderDelay = ({
  int unit,
  int steps,
  num value,
  num min,
  num max,
  bool on,
  bool editable
});

/// Presentation and safety adaptations for provider-specific wire semantics.
/// Unknown providers never acquire an analyser or infer a master DSP target.
abstract class MixerProviderPolicy {
  const MixerProviderPolicy();

  String? commonModeLabel(String group, int index) => null;
  /// The mode of [group] that a mixer starts with. A page shows it quietly,
  /// so that the others stand out.
  int? normalRouteMode(String group) => null;
  /// The type of an effect slot with nothing in it.
  String? get emptyFxType => null;
  // Direct commands are opt-in. A missing guarded descriptor must never
  // turn a group switch into an unchecked master write.
  bool get directMuteGroupSwitches => false;
  // A missing inspection cannot silently change a reviewed send into a
  // selected-mix fader. Keep its tile locked until the provider responds.
  bool get reviewMonitorTiles => false;
  // A routed source pins the same observed row as its input stage.
  String? monitorRouteField(String key) => null;
  ProviderMonitorProcessor? monitorProcessor(String key) => null;
  // Unknown advertised socket families keep their own labels. Only a
  // provider can declare a fixed width before the first sample arrives.
  ProviderMeterPort? physicalMeterPort(String target) {
    final parts = target.split('/');
    if (parts.length < 2 ||
        (parts.first != 'input' && parts.first != 'physical')) {
      return null;
    }
    final family = parts[1];
    final side = parts.first == 'input' ? 'Input' : 'Physical';
    final suffix =
        parts.length > 2 ? ' ${int.tryParse(parts.last) ?? parts.last}' : '';
    return (group: '$side $family', label: '$family$suffix', stereo: null);
  }

  AutomixGainState automixGainState(
          double group, List<DestinationControlVm> settings) =>
      AutomixGainState.unavailable;

  /// The setting that turns on the automix group a channel is in.
  AutomixGroup? automixGroup(double? Function(String leaf) value) => null;
  // Match both the control and its dispatch contract. A missing selector
  // must never route a shared physical change through a legacy command.
  ProviderCompensatedInput? compensatedInput(String field, String? selector) =>
      null;
  bool get requiresRoutedPreamp => false;
  String? get preampStateLeaf => null;
  String? get gainMatchApproval => null;

  /// An empty list permits normal gain edits. Null rejects malformed data.
  List<PreampGainVm>? gainMatchChoices(Map<String, dynamic> state) => const [];
  String? inputStageLeaf(String field) => null;
  ({String target, String guard, String observed})? inputRouteStage(
          String field) =>
      null;
  bool channelSpectrumTarget(Iterable<DestinationControlVm> controls) => false;
  bool get masterChannelProcessing => false;
  OutputEqSelector? outputEqSelector(
      Iterable<DestinationControlVm> controls) => null;
  bool get syntheticSpectrum => false;
  bool get offlineValues => false;
  bool get additiveControlGroups => false;
  String? get controlGroupLaw => null;
  int get legacyAuxCount => 0;
  EqCutModel get cutModel => EqCutModel.unavailable;
  EqBellModel get bellModel => EqBellModel.standard;
  EqShelfModel get shelfModel => EqShelfModel.standard;
  bool get shelfUsesQ => true;
  bool get hpfInResponse => true;
  bool get useNativeEqChoices => true;
  /// Whether the mixer measures its gates. Without it there are no meters.
  bool get gateMeters => true;
  String parameterLeaf(String leaf) => leaf;
  String? get eqBandCountLeaf => null;
  bool isProviderDspRange(String leaf) => false;
  bool isInputRoutingField(String leaf) => false;
  // Some providers version taps independently from their source socket.
  bool routingControlMatches(DestinationControlVm control, Object? guard) =>
      true;
  bool isDspField(String leaf) => false;
  Object quantizeParameter(String leaf, Object value) => value;
  int? eqPresentationType(int? native) => native;
  int eqNativeType(EqFilterShape shape) => shape.value;
  int sourceSelection(int value) => value;
  int hpfSlope(double? native) => 12;

  /// The shape of an output EQ band that lists no shapes. Without one, the
  /// curve of an output that has no strip is not drawn.
  EqFilterShape? get fixedOutputEqShape => null;
  int eqBandCount(double? reported, bool hasSix) =>
      reported != null &&
              reported.isFinite &&
              reported > 0 &&
              reported == reported.roundToDouble()
          ? reported.toInt()
          : (hasSix ? 6 : 4);
  bool skipRecalledField(String field, Map<String, dynamic> values) => false;
  bool validRawPreset(String field, double value) => true;

  /// The settings that tell the loaded model of a processor, where only the
  /// standard one (0) has presets. A strip has one of them.
  List<String> presetModelFields(ProcessorPresetKind kind) => const [];

  /// What makes a processor the plain one that works on its own signal, before
  /// any of its other values. Null where that is not known of this mixer.
  Map<String, Object>? plainProcessor(ProcessorPresetKind kind) => null;

  /// What the type of an effect sounds like. Null for anything else, and for
  /// two effects in one.
  EffectSound? effectSound(String type) => null;

  /// The reverbs and delays that are loaded and take sends.
  List<ProviderEffect> effects(
    List<ProviderEffectSlot> slots,
    List<DestinationControlVm> controls,
    List<Map<String, dynamic>> routing,
  ) => [
    for (final slot in slots)
      if (effectSound(slot.type) case final sound?)
        (send: slot.target, sound: sound),
  ];

  /// The send that holds the tap of this one, where two share it.
  int sendTapSlot(int slot) => slot;

  /// Whether a send leaves the channel behind its fader. Null while unknown.
  bool? sendAfterFader(
    double? tap,
    String destination,
    List<DestinationControlVm> controls,
  ) => null;

  /// A setting that the mixer shows on this kind of strip but never changes.
  bool presetFieldFixed(String field, String? stripKind) => false;
  bool eqQEditable(EqFilterShape? shape) => true;
  List<ChannelModeChoice> get sourceModeChoices => const [];
  bool get supportsDelayCodec => false;
  ProviderDelayUnit? delayUnit(int unit) => null;
  ProviderSourceMode? decodeSourceMode(Object? raw) => null;
  Object? encodeSourceMode(ChannelSourceModeVm snapshot, int mode) => null;
  ProviderSourceSetting? decodeSourceSetting(Object? raw) => null;
  Object? encodeSourceSetting(String target, String value) => null;
  ProviderDelay? decodeDelay(Object? raw, double? currentUnit) => null;
  Object? encodeDelay(ChannelDelayVm snapshot, double value) => null;
}

/// The gate and compressor of X Air and X32 have the same settings.
Map<String, Object>? _xPlainProcessor(ProcessorPresetKind kind) =>
    switch (kind) {
      ProcessorPresetKind.gate => const {
        'gate_mode': 3,
        'gate_key_src': 0,
        'gate_filter_on': false,
      },
      ProcessorPresetKind.compressor => const {
        'comp_mode': 0,
        'comp_key_src': 0,
        'comp_filter_on': false,
        'comp_auto': false,
        'comp_mix': 100,
      },
      _ => null,
    };

EffectSound? _xEffectSound(String type) => switch (type) {
  'HALL' || 'AMBI' || 'RPLT' || 'ROOM' || 'CHAM' || 'PLAT' || 'VREV' ||
  'VRM' || 'GATE' || 'RVRS' => EffectSound.reverb,
  'DLY' || '3TAP' || '4TAP' => EffectSound.delay,
  _ => null,
};

bool? _xSendAfterFader(double? tap) => tap == null ? null : tap == 4;

class XairProviderPolicy extends MixerProviderPolicy {
  const XairProviderPolicy();
  @override
  Map<String, Object>? plainProcessor(ProcessorPresetKind kind) =>
      _xPlainProcessor(kind);
  @override
  EffectSound? effectSound(String type) => _xEffectSound(type);
  @override
  bool? sendAfterFader(double? tap, String destination,
          List<DestinationControlVm> controls) =>
      _xSendAfterFader(tap);
  @override
  bool get reviewMonitorTiles => true;
  @override
  String? monitorRouteField(String key) =>
      key == 'aux' || monitorProcessor(key) != null
          ? parameterLeaf('provider:return_trim')
          : null;
  @override
  ProviderMonitorProcessor? monitorProcessor(String key) =>
      key.startsWith('fxret/')
          ? (surface: 'fx', control: 'insert_mode', send: 0, local: _localReturn)
          : null;

  static bool? _localReturn(Map guard) => switch (guard) {
        {'return_bank': 0, 'active': false} => true,
        {'return_bank': 1, 'active': true} => false,
        _ => null,
      };

  @override
  ProviderMeterPort? physicalMeterPort(String target) {
    if (target == 'physical/main' || target == 'physical/phones') {
      return (
        group: 'Main and phones',
        label: target == 'physical/main' ? 'Main' : 'Phones',
        stereo: true,
      );
    }
    final leaf = target.lastIndexOf('/');
    final number = int.tryParse(target.substring(leaf + 1));
    if (leaf <= 0 || number == null || number <= 0) {
      return super.physicalMeterPort(target);
    }
    final port = switch (target.substring(0, leaf)) {
      'input/mic' => ('Mic inputs', 'Mic'),
      'input/line' => ('Line inputs', 'Line'),
      'input/aux' => ('Aux inputs', 'Aux'),
      'input/usb' => ('USB returns', 'USB'),
      'physical/aux' => ('Aux outputs', 'Aux'),
      'physical/p16' => ('P16 outputs', 'P16'),
      'physical/usb' => ('USB sends', 'USB'),
      _ => null,
    };
    if (port == null) return super.physicalMeterPort(target);
    return (group: port.$1, label: '${port.$2} $number', stereo: false);
  }

  @override
  bool routingControlMatches(DestinationControlVm control, Object? guard) =>
      guard is Map &&
      control.authority == 'verified' &&
      control.revision != null &&
      control.revision == guard['revision'] &&
      control.generation != null &&
      control.generation == guard['generation'];

  @override
  AutomixGroup? automixGroup(double? Function(String leaf) value) =>
      _automixGroup(value('automix_group'));

  @override
  AutomixGainState automixGainState(
      double group, List<DestinationControlVm> settings) {
    if (group == 0) return AutomixGainState.off;
    final id = _automixGroup(group)?.id;
    final enable = settings
        .where((row) => row.target == 'automix' && row.id == id)
        .firstOrNull;
    if (enable == null || !enable.available || enable.authority != 'verified') {
      return AutomixGainState.unavailable;
    }
    return switch (enable.value) {
      0 => AutomixGainState.disabled,
      1 => AutomixGainState.metering,
      _ => AutomixGainState.unavailable,
    };
  }

  @override
  bool isDspField(String leaf) => leaf == 'xair:return_trim';
  @override
  String? commonModeLabel(String group, int index) =>
      group == 'ReturnBank' && index == 1 ? 'Local' : null;
  @override
  int? normalRouteMode(String group) =>
      group == 'Bank' || group == 'ReturnBank' ? 1 : null;
  @override
  bool get requiresRoutedPreamp => true;
  @override
  String parameterLeaf(String leaf) => switch (leaf) {
        'provider:automix_gain' => 'xair:automix_gain',
        'provider:return_trim' => 'xair:return_trim',
        _ => leaf,
      };
  @override
  ProviderCompensatedInput? compensatedInput(String field, String? selector) =>
      switch ((field, selector)) {
        ('trim', null) =>
          (label: 'Trim', independentHead: false, phantomOff: false),
        ('gain', 'gain') =>
          (label: 'Gain', independentHead: true, phantomOff: true),
        _ => null,
      };
  @override
  String get preampStateLeaf => 'xair:preamp_state';
  @override
  String get gainMatchApproval => 'xair:gain_sync';

  @override
  List<PreampGainVm>? gainMatchChoices(Map<String, dynamic> state) {
    if (!state.containsKey('gain_sync') && !state.containsKey('gain_revisions')) {
      return const [];
    }
    final rows = state['gain_sync'];
    final revisions = state['gain_revisions'];
    final members = state['members'];
    final min = state['gain_min'];
    final max = state['gain_max'];
    if (state['guard_value'] != true ||
        state['preamp_link'] != true ||
        state['gain_available'] != true ||
        min is! num || max is! num ||
        rows is! List || members is! List ||
        rows.length < 2 || rows.length > members.length ||
        revisions is! List || revisions.length != rows.length ||
        revisions.any((r) => r is! int || r < 0)) {
      return null;
    }
    final result = <PreampGainVm>[];
    final sources = <String>{};
    for (final row in rows) {
      if (row is! Map) return null;
      final source = row['source'];
      final gain = row['gain_db'];
      if (source is! String || source.trim().isEmpty || !sources.add(source) ||
          gain is! num || !gain.isFinite || gain < min || gain > max) {
        return null;
      }
      result.add((source: source, gain: gain.toDouble()));
    }
    if (!sources.contains(state['source']) ||
        result.every((r) => r.gain == result.first.gain)) {
      return null;
    }
    return List.unmodifiable(result);
  }

  @override
  ({String target, String guard, String observed})? inputRouteStage(
          String field) =>
      field == 'xair:return_trim'
          ? (
              target: 'return_usb',
              guard: 'xair:return_scope',
              observed: 'trim_db',
            )
          : null;
  @override
  String? inputStageLeaf(String field) => switch (field) {
        'trim' || 'polarity' || 'hpf_on' || 'hpf_freq' => 'xair:input_stage',
        _ => null,
      };
  @override
  bool channelSpectrumTarget(Iterable<DestinationControlVm> controls) =>
      controls.any((row) => row.surface == 'output_rta' && row.target == 'rta');
  @override
  OutputEqSelector? outputEqSelector(
      Iterable<DestinationControlVm> controls) {
    final mode = controls
        .where((c) => c.surface == 'output_geq' && c.id == 'eq_mode')
        .singleOrNull;
    if (mode == null) return null;
    final active = mode.authority == 'verified' && mode.available
        ? switch (mode.value) {
            0 => OutputEqKind.parametric,
            1 || 2 => OutputEqKind.graphic,
            _ => null,
          }
        : null;
    return (control: mode, active: active);
  }
  @override
  bool get masterChannelProcessing => true;
  @override
  int get legacyAuxCount => 6;
  @override
  EqCutModel get cutModel => EqCutModel.xairButterworth96k;
  @override
  EqBellModel get bellModel => EqBellModel.xair96k;
  @override
  EqShelfModel get shelfModel => EqShelfModel.xair96k;
}

AutomixGroup? _automixGroup(double? group) => switch (group) {
      1 => (id: 'enable_x', label: 'X'),
      2 => (id: 'enable_y', label: 'Y'),
      _ => null,
    };

class X32ProviderPolicy extends MixerProviderPolicy {
  const X32ProviderPolicy();
  @override
  Map<String, Object>? plainProcessor(ProcessorPresetKind kind) =>
      _xPlainProcessor(kind);
  @override
  EffectSound? effectSound(String type) => _xEffectSound(type);
  @override
  bool? sendAfterFader(double? tap, String destination,
          List<DestinationControlVm> controls) =>
      _xSendAfterFader(tap);

  @override
  int sendTapSlot(int slot) => slot.isEven ? slot - 1 : slot;

  /// An effect listens to a mix bus. Source 1 is an insert, 2 is the first bus.
  @override
  List<ProviderEffect> effects(
    List<ProviderEffectSlot> slots,
    List<DestinationControlVm> controls,
    List<Map<String, dynamic>> routing,
  ) => [
    for (final slot in slots)
      if (effectSound(slot.type) case final sound?)
        for (final route in routing)
          if (route['destination'] ==
                  'fx/source/${'${slot.slot}'.padLeft(2, '0')}/l' &&
              route['group'] == 'Source')
            if (route['index'] case final num index
                when index >= 2 && index <= 17)
              (
                send: 'bus/${'${index.toInt() - 1}'.padLeft(2, '0')}',
                sound: sound,
              ),
  ];
  @override
  bool channelSpectrumTarget(Iterable<DestinationControlVm> controls) => true;
  @override
  bool get directMuteGroupSwitches => true;
  @override
  AutomixGroup? automixGroup(double? Function(String leaf) value) =>
      _automixGroup(value('automix_group'));

  @override
  AutomixGainState automixGainState(
      double group, List<DestinationControlVm> settings) {
    if (group == 0) return AutomixGainState.off;
    final id = _automixGroup(group)?.id;
    final off = settings.any((row) =>
        row.target == 'automix' &&
        row.id == id &&
        row.authority == 'verified' &&
        row.value == 0);
    return off ? AutomixGainState.disabled : AutomixGainState.metering;
  }

  @override
  bool get masterChannelProcessing => true;
  @override
  String get eqBandCountLeaf => 'x32:eq_bands';
  @override
  bool get requiresRoutedPreamp => true;
  @override
  String get preampStateLeaf => 'x32:preamp_state';
  @override
  String parameterLeaf(String leaf) => switch (leaf) {
        'provider:automix_gain' => 'x32:automix_gain',
        'provider:insert_position' => 'x32:insert_pos',
        _ => leaf,
      };
  // Documented native EQ enum (implementation Xeqty1): 0 LCut, 1 LShv, 2 PEQ, 3 VEQ,
  // 4 HShv, 5 HCut - identical to the canonical presentation values.
  // Out-of-range natives stay unrepresented; no X-Air DSP response model is
  // assumed, so cuts/VEQ render as unavailable until a verified model lands.
  @override
  int? eqPresentationType(int? native) =>
      native != null && native >= 0 && native <= 5 ? native : null;
  @override
  int eqNativeType(EqFilterShape shape) => shape.value;
  // Documented HPF slopes (implementation Xhslop): native 0..2 = 12/18/24 dB/oct.
  @override
  int hpfSlope(double? native) => switch (native?.toInt()) {
        0 => 12,
        1 => 18,
        2 => 24,
        _ => 12,
      };
}

class Dl32sProviderPolicy extends MixerProviderPolicy {
  const Dl32sProviderPolicy();
  @override
  Map<String, Object>? plainProcessor(ProcessorPresetKind kind) =>
      switch (kind) {
        ProcessorPresetKind.gate => const {'gate_mode': 0},
        ProcessorPresetKind.compressor => const {'comp_mode': 0},
        _ => null,
      };

  // Algorithm ids: 2 to 10 are reverbs and 11 to 15 are delays.
  @override
  List<ProviderEffect> effects(
    List<ProviderEffectSlot> slots,
    List<DestinationControlVm> controls,
    List<Map<String, dynamic>> routing,
  ) => [
    for (final row in controls)
      if (row.surface == 'fx' &&
          row.id == 'algorithm' &&
          row.authority == 'verified')
        if (row.value case final value? when value >= 2 && value <= 15)
          (
            send: row.target,
            sound: value <= 10 ? EffectSound.reverb : EffectSound.delay,
          ),
  ];
  @override
  bool? sendAfterFader(double? tap, String destination,
      List<DestinationControlVm> controls) {
    final row = controls
        .where((c) => c.target == destination && c.id == 'send_source')
        .firstOrNull;
    return row == null || row.authority != 'verified' || row.value == null
        ? null
        : row.value == 0;
  }

  @override
  EqFilterShape? get fixedOutputEqShape => EqFilterShape.bell;
  @override
  bool channelSpectrumTarget(Iterable<DestinationControlVm> controls) => true;
  @override
  bool get directMuteGroupSwitches => true;
  // DL32S control reference pp. 54–55. A fully closed member or VCA
  // overrides the algebraic dB sum for control indication.
  @override
  bool get additiveControlGroups => true;
  @override
  bool get shelfUsesQ => false;
  @override
  bool get useNativeEqChoices => false;
  @override
  int? eqPresentationType(int? native) => switch (native) {
        2 => EqFilterShape.bell.value,
        3 => EqFilterShape.lowShelf.value,
        4 => EqFilterShape.highShelf.value,
        _ => null,
      };
  @override
  int eqNativeType(EqFilterShape shape) =>
      shape == EqFilterShape.lowShelf ? 3 : shape.value;
  @override
  int sourceSelection(int value) => 1 - value;
  @override
  bool eqQEditable(EqFilterShape? shape) => shape == EqFilterShape.bell;
  @override
  bool skipRecalledField(String field, Map<String, dynamic> values) {
    final band = RegExp(r'^eq([1-4])_q$').firstMatch(field);
    return band != null && values['eq${band[1]}_type'] != 2;
  }

  @override
  bool validRawPreset(String field, double value) =>
      !const {'eq_mode', 'gate_mode', 'comp_mode', 'comp_knee'}
          .contains(field) ||
      value == 0 ||
      value == 1;
}

class WingProviderPolicy extends MixerProviderPolicy {
  const WingProviderPolicy();
  @override
  Map<String, Object>? plainProcessor(ProcessorPresetKind kind) =>
      switch (kind) {
        ProcessorPresetKind.gate => const {
          'gate_key_src': 0,
          'gate_filter_type': 0,
        },
        ProcessorPresetKind.compressor => const {
          'comp_key_src': 0,
          'comp_filter_type': 0,
          'comp_auto': false,
          'comp_mix': 100,
        },
        _ => null,
      };
  @override
  EffectSound? effectSound(String type) => switch (type) {
        'HALL' || 'ROOM' || 'CHAMBER' || 'PLATE' || 'CONCERT' || 'AMBI' ||
        'V-ROOM' || 'V-REV' || 'V-PLATE' || 'GATED' || 'REVERSE' ||
        'SHIMMER' || 'SPRING' || 'VSS3' || 'BPLATE' => EffectSound.reverb,
        'ST-DL' || 'TAP-DL' || 'TAPE-DL' || 'OILCAN' || 'BBD-DL' =>
          EffectSound.delay,
        _ => null,
      };
  @override
  bool? sendAfterFader(double? tap, String destination,
          List<DestinationControlVm> controls) =>
      tap == null ? null : tap == 4;
  // A channel joins an automix group with its second insert.
  @override
  AutomixGroup? automixGroup(double? Function(String leaf) value) =>
      _automixGroup(value('provider:post_insert_mode'));
  @override
  bool channelSpectrumTarget(Iterable<DestinationControlVm> controls) => true;
  @override
  String? get emptyFxType => 'NONE';
  @override
  bool get masterChannelProcessing => true;
  @override
  bool get directMuteGroupSwitches => true;
  @override
  bool get hpfInResponse => false;
  @override
  List<String> presetModelFields(ProcessorPresetKind kind) => switch (kind) {
        ProcessorPresetKind.eq => const ['eq_mode'],
        ProcessorPresetKind.gate => const ['gate_mode', 'wing:gate_model'],
        ProcessorPresetKind.compressor =>
          const ['comp_mode', 'wing:comp_model'],
        _ => const [],
      };
  // Only the outer bands have a choice of shapes.
  @override
  bool presetFieldFixed(String field, String? stripKind) {
    final band = RegExp(r'^eq(\d+)_type$').firstMatch(field)?[1];
    if (band == null) return false;
    final last = const {'in', 'ret'}.contains(stripKind) ? '6' : '8';
    return band != '1' && band != last;
  }

  static const _sourceCodes = ['M', 'ST', 'M/S'];
  static const _delayCodes = ['M', 'FT', 'MS', 'SMP'];
  @override
  bool get supportsDelayCodec => true;
  @override
  List<ChannelModeChoice> get sourceModeChoices => const [
        (value: 0, label: 'Mono'),
        (value: 1, label: 'Stereo'),
        (value: 2, label: 'Mid/side'),
      ];
  @override
  ProviderDelayUnit? delayUnit(int unit) => switch (unit) {
        0 => (label: 'm', precision: 2),
        1 => (label: 'ft', precision: 2),
        2 => (label: 'ms', precision: 2),
        3 => (label: 'samples', precision: 0),
        _ => null,
      };
  @override
  ProviderSourceMode? decodeSourceMode(Object? raw) {
    if (raw is! String) return null;
    final parts = raw.split(':');
    if (parts.length != 2) return null;
    final mode = _sourceCodes.indexOf(parts[1]);
    final port = parts[0].split('/');
    if (mode < 0 || port.length != 2 || int.tryParse(port[1]) == null) {
      return null;
    }
    return (target: parts[0], group: port[0], port: port[1], mode: mode);
  }

  /// `A/1:Vocal`. The value can hold a colon itself.
  @override
  ProviderSourceSetting? decodeSourceSetting(Object? raw) {
    if (raw is! String) return null;
    final colon = raw.indexOf(':');
    if (colon < 0) return null;
    final target = raw.substring(0, colon);
    final port = target.split('/');
    if (port.length != 2 || int.tryParse(port[1]) == null) return null;
    return (
      target: target,
      group: port[0],
      port: port[1],
      value: raw.substring(colon + 1)
    );
  }

  @override
  Object? encodeSourceSetting(String target, String value) => '$target:$value';

  @override
  Object? encodeSourceMode(ChannelSourceModeVm snapshot, int mode) {
    if (mode < 0 ||
        mode >= _sourceCodes.length ||
        snapshot.mode < 0 ||
        snapshot.mode >= _sourceCodes.length) {
      return null;
    }
    return '${snapshot.target}:${_sourceCodes[snapshot.mode]}>${_sourceCodes[mode]}';
  }

  @override
  ProviderDelay? decodeDelay(Object? raw, double? currentUnit) {
    if (raw is! String) return null;
    try {
      final data = jsonDecode(raw);
      if (data is! Map) return null;
      final unit = data['unit'],
          value = data['value'],
          min = data['min'],
          max = data['max'],
          steps = data['steps'];
      if (unit is! int ||
          unit < 0 ||
          unit >= _delayCodes.length ||
          value is! num ||
          min is! num ||
          max is! num ||
          steps is! int ||
          steps < 0 ||
          !value.isFinite ||
          !min.isFinite ||
          !max.isFinite ||
          min >= max ||
          value < min ||
          value > max ||
          data['on'] is! bool ||
          data['editable'] is! bool ||
          currentUnit != unit) {
        return null;
      }
      return (
        unit: unit,
        value: value,
        min: min,
        max: max,
        steps: steps,
        on: data['on'] as bool,
        editable: data['editable'] as bool
      );
    } catch (_) {
      return null;
    }
  }

  @override
  Object? encodeDelay(ChannelDelayVm snapshot, double value) {
    if (snapshot.unit < 0 ||
        snapshot.unit >= _delayCodes.length ||
        !value.isFinite ||
        value < snapshot.min ||
        value > snapshot.max) {
      return null;
    }
    final step = snapshot.steps > 1
        ? (snapshot.max - snapshot.min) / (snapshot.steps - 1)
        : 0.0;
    final snapped = step > 0
        ? (snapshot.min + ((value - snapshot.min) / step).round() * step)
            .clamp(snapshot.min, snapshot.max)
        : value;
    return '${_delayCodes[snapshot.unit]}:$snapped';
  }

  @override
  String parameterLeaf(String leaf) => leaf.startsWith('provider:')
      ? 'wing:${leaf.substring('provider:'.length)}'
      : leaf;
  @override
  bool isInputRoutingField(String leaf) =>
      leaf.startsWith('wing:source_');
  @override
  bool isDspField(String leaf) =>
      RegExp(r'^wing:(eq_|filter_|hcf_)').hasMatch(leaf);
  @override
  String get eqBandCountLeaf => 'wing:eq_bands';
  @override
  bool isProviderDspRange(String leaf) =>
      leaf == 'wing:hcf_freq' ||
      leaf == 'wing:input_balance' ||
      leaf == 'wing:width' ||
      leaf.startsWith('wing:filter_') &&
          leaf != 'wing:filter_on' &&
          leaf != 'wing:filter_model';
  @override
  Object quantizeParameter(String leaf, Object value) {
    if (value is! num) return value;
    if (leaf == 'wing:width') return (value / 5).round() * 5.0;
    if (leaf == 'wing:input_balance') return (value * 10).round() / 10;
    return value;
  }

  @override
  int hpfSlope(double? native) =>
      native == null ? 12 : const [6, 12, 18, 24][native.toInt().clamp(0, 3)];
  @override
  int eqBandCount(double? reported, bool hasSix) =>
      (reported?.toInt() ?? (hasSix ? 6 : 4)).clamp(4, 8);
}

class SoundcraftUiProviderPolicy extends MixerProviderPolicy {
  const SoundcraftUiProviderPolicy();
  @override
  bool get directMuteGroupSwitches => true;
  @override
  bool get gateMeters => false;
  @override
  AutomixGroup? automixGroup(double? Function(String leaf) value) =>
      switch (value('automix_group')) {
        0 => (id: 'enable_a', label: 'A'),
        1 => (id: 'enable_b', label: 'B'),
        _ => null,
      };
  @override
  AutomixGainState automixGainState(
      double group, List<DestinationControlVm> settings) {
    if (group < 0) return AutomixGainState.off;
    final id = automixGroup((_) => group)?.id;
    final enable = settings
        .where((row) => row.target == 'automix' && row.id == id)
        .firstOrNull;
    if (enable == null || !enable.available || enable.authority != 'verified') {
      return AutomixGainState.unavailable;
    }
    return switch (enable.value) {
      0 => AutomixGainState.disabled,
      1 => AutomixGainState.metering,
      _ => AutomixGainState.unavailable,
    };
  }
  @override
  bool channelSpectrumTarget(Iterable<DestinationControlVm> controls) =>
      controls.any((row) => row.surface == 'output_rta' && row.target == 'rta');
  @override
  bool isDspField(String leaf) =>
      RegExp(r'^soundcraft-ui:(lpf_|deesser_)').hasMatch(leaf);
  @override
  bool isProviderDspRange(String leaf) => const [
        'soundcraft-ui:lpf_freq',
        'soundcraft-ui:deesser_freq',
        'soundcraft-ui:deesser_thr',
        'soundcraft-ui:deesser_ratio',
      ].contains(leaf);
  @override
  String parameterLeaf(String leaf) => leaf.startsWith('provider:')
      ? 'soundcraft-ui:${switch (leaf.substring('provider:'.length)) {
          'hcf_freq' => 'lpf_freq',
          'hcf_slope' => 'lpf_slope',
          final own => own,
        }}'
      : leaf;
  // Input EQ bands b1..b4 are bells and carry no filter type.
  @override
  int? eqPresentationType(int? native) => EqFilterShape.bell.value;
  // Ui24R HPF slope keys: native 0/1/2 = 12/24/36 dB/oct.
  @override
  int hpfSlope(double? native) => switch (native?.toInt()) {
        0 => 12,
        1 => 24,
        2 => 36,
        _ => 12,
      };
}

class QuProviderPolicy extends MixerProviderPolicy {
  const QuProviderPolicy();
  @override
  bool get directMuteGroupSwitches => true;
  // The two middle bands are always bells and report no type.
  @override
  int? eqPresentationType(int? native) => native ?? EqFilterShape.bell.value;
  @override
  EqFilterShape? get fixedOutputEqShape => EqFilterShape.bell;
  @override
  bool get shelfUsesQ => false;
}

class SqProviderPolicy extends MixerProviderPolicy {
  const SqProviderPolicy();
  @override
  bool get directMuteGroupSwitches => true;
}

class DliveProviderPolicy extends MixerProviderPolicy {
  const DliveProviderPolicy();
  @override
  bool get directMuteGroupSwitches => true;
  @override
  bool get shelfUsesQ => false;
  // The two middle bands are always bells and report no type.
  @override
  int? eqPresentationType(int? native) => native ?? EqFilterShape.bell.value;
}

class YamahaProviderPolicy extends MixerProviderPolicy {
  const YamahaProviderPolicy();
  @override
  bool get directMuteGroupSwitches => true;
  @override
  bool isDspField(String leaf) =>
      RegExp(r'^yamaha:lpf_').hasMatch(leaf);
  @override
  bool isProviderDspRange(String leaf) => leaf == 'yamaha:lpf_freq';
  @override
  String parameterLeaf(String leaf) => leaf.startsWith('provider:')
      ? 'yamaha:${switch (leaf.substring('provider:'.length)) {
          'hcf_on' => 'lpf_on',
          'hcf_freq' => 'lpf_freq',
          final own => own,
        }}'
      : leaf;
  // The two middle bands are always bells and report no type.
  @override
  int? eqPresentationType(int? native) => native ?? EqFilterShape.bell.value;
}

class StudioLiveProviderPolicy extends MixerProviderPolicy {
  const StudioLiveProviderPolicy();
  @override
  bool get directMuteGroupSwitches => true;
}

class SimProviderPolicy extends MixerProviderPolicy {
  const SimProviderPolicy();
  @override
  Map<String, Object>? plainProcessor(ProcessorPresetKind kind) =>
      switch (kind) {
        ProcessorPresetKind.gate => const {'gate_mode': 1},
        ProcessorPresetKind.compressor => const {
          'comp_mode': 0,
          'comp_auto': false,
          'comp_mix': 100,
        },
        _ => null,
      };
  @override
  EffectSound? effectSound(String type) => switch (type) {
        'hall' || 'plate' || 'room' => EffectSound.reverb,
        'delay' => EffectSound.delay,
        _ => null,
      };
  @override
  bool? sendAfterFader(double? tap, String destination,
          List<DestinationControlVm> controls) =>
      tap == null ? null : tap == 4;
  @override
  bool get directMuteGroupSwitches => true;
  @override
  String get controlGroupLaw => 'design';
  @override
  bool get additiveControlGroups => true;
  // The native simulator advertises Main and bus strips with canonical DSP
  // parameters. The fallback still needs an actual target strip to open it.
  @override
  bool get masterChannelProcessing => true;
  @override
  bool get syntheticSpectrum => true;
  @override
  bool get offlineValues => true;
  @override
  int get legacyAuxCount => 6;
}

class UnsupportedProviderPolicy extends MixerProviderPolicy {
  const UnsupportedProviderPolicy();
  @override
  bool get hpfInResponse => false;
  @override
  bool get shelfUsesQ => false;
}

MixerProviderPolicy mixerProviderPolicy(String driver) => switch (driver) {
      'xair' => const XairProviderPolicy(),
      'x32' => const X32ProviderPolicy(),
      'dl32s' => const Dl32sProviderPolicy(),
      'wing' => const WingProviderPolicy(),
      'soundcraft-ui' => const SoundcraftUiProviderPolicy(),
      'qu' => const QuProviderPolicy(),
      'yamaha' => const YamahaProviderPolicy(),
      'studiolive' => const StudioLiveProviderPolicy(),
      'sq' => const SqProviderPolicy(),
      'dlive' => const DliveProviderPolicy(),
      'sim' => const SimProviderPolicy(),
      _ => const UnsupportedProviderPolicy(),
    };
