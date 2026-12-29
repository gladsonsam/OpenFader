// Shell adapter: fx responsibility. The shell owns polling.
import 'dart:convert' show jsonEncode;
import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../engine.dart';
import '../core/fx_position_scale.dart';
import '../core/fx_presets.dart';
import '../core/mixer_provider_policy.dart';
import '../core/output_meters.dart';
import '../core/preset_list.dart';
import '../core/store.dart' as ps;
import '../core/access_limits.dart';
import '../mixer/custom_buttons.dart';
import '../screens/fx.dart';
import 'store_adapter.dart';

class ShellFxStore extends ShellStoreAdapter implements FxStore {
  ShellFxStore(super.app) {
    app.addListener(_syncTapContext);
    _syncTapContext();
  }

  int _sel = 0;
  final Map<int, ValueNotifier<double>> _meters = {};
  final Stopwatch _tapClock = Stopwatch()..start();
  final Map<String, int> _tapTimes = {};
  final Set<String> _tapWrites = {};
  int? _tapSession;
  Object? _legacyTapContext;
  FxTapSequence? _tempo, _pendingTempo;
  FxParameter? _tapStart;
  int _editEpoch = 0;
  String? _selectedBank;
  bool _linkedBanks = false;

  bool get _globalAccessAllowed => _allowed(_cur);

  String? get _emptyType => mixerProviderPolicy(engine.driver).emptyFxType;

  bool _allowed(FxSlot? slot) =>
      app.accessFamilyAllowed(AccessFamily.fx) &&
      (slot == null ||
          app.accessTargetAllowed(slot.target));

  /// The effects a button can switch or tap, with the checks of the FX page.
  List<ButtonTarget> get buttonTargets {
    String limited(bool allowed) =>
        allowed ? 'Not possible now' : 'Limited for you';
    if (_nativeRack) {
      return [
        for (final control in destinationControls)
          if (!control.readOnly && (control.canTapTempo || control.isSwitch))
            _nativeButton(control, limited),
      ];
    }
    return [
      for (final s in _raw)
        if (engine.fxStateControls)
          ButtonTarget(
            ButtonKind.effect,
            '${s.slot}',
            _buttonName(s),
            place: 'FX ${s.slot}',
            on: s.on,
            reason: _allowed(s) ? null : limited(false),
            act: () async {
              final now = _raw.where((o) => o.slot == s.slot).firstOrNull;
              if (now != null) _setOn(now, !now.on);
              return null;
            },
          )
        else if (_effectSwitch(s) case final effect?)
          ButtonTarget(
            ButtonKind.effect,
            '${s.slot}',
            _buttonName(s),
            place: 'FX ${s.slot}',
            on: effect.on,
            reason: effect.reason,
            act: () async {
              final now = _raw.where((o) => o.slot == s.slot).firstOrNull;
              final effect = now == null ? null : _effectSwitch(now);
              final on = effect?.on;
              return effect == null || on == null
                  ? limited(true)
                  : effect.reason ?? await effect.set(!on);
            },
          ),
      for (final s in _raw)
        if (_tapTargetOf(s) != null)
          ButtonTarget(
            ButtonKind.tap,
            '${s.slot}',
            _buttonName(s),
            place: 'FX ${s.slot}',
            reason: _tapBindingOf(s, linked: false) == null
                ? limited(_allowed(s))
                : null,
            act: () {
              // The taps belong to the slot that is open on the FX page.
              if (_cur?.slot != s.slot) selectSlot(s.slot);
              return tap();
            },
          ),
    ];
  }

  /// By slot: the switches that were on when an effect was taken out. A side
  /// that was off before stays off when it comes back. With [partly] the mixer
  /// has not confirmed all of them yet, so the ones it did belong to it too.
  final Map<int, ({int session, String type, Set<String> ids, bool partly})>
  _takenOut = {};

  /// The inserts that hold the effect come first, because they leave the
  /// strips as they are. Else it is the switch in the effect itself.
  FxEffectSwitch? _effectSwitch(FxSlot slot) {
    if (engine.fxStateControls) return null;
    String? reason(bool ready, bool allowed) => ready
        ? null
        : allowed
        ? 'Not possible now'
        : 'Limited for you';
    final insert = _insertOf(slot);
    if (insert != null) {
      return FxEffectSwitch(
        on: insert.valueLabel == null ? null : insert.value == 1,
        inserts: insert.description,
        reason: reason(
          destinationControlIsCurrent(insert),
          app.accessFamilyAllowed(AccessFamily.fx) &&
              insert.members.every(app.accessTargetAllowed),
        ),
        set: (on) {
          final now = _insertOf(slot);
          return now == null || !now.sameSetting(insert)
              ? Future.value('FX slot changed. Reopen this control.')
              : setDestinationControl(now, on ? 1 : 0);
        },
      );
    }
    final ids = _ownSwitches(slot);
    if (ids.isEmpty) return null;
    return FxEffectSwitch(
      on: ids.any((id) => slot.params[id]! >= 0.5),
      reason: reason(_ownSwitchesReady(slot, ids), _allowed(slot)),
      set: (on) => _setOwnSwitches(slot, ids, on),
    );
  }

  DestinationControlVm? _insertOf(FxSlot slot) => engine.destinationControls
      .where((row) => row.surface == 'fx_insert' && row.target == slot.target)
      .firstOrNull;

  /// The parameters that switch the whole effect, once all are known.
  List<String> _ownSwitches(FxSlot slot) {
    final ids = _typeMetadata(slot.type)?['switches'];
    if (ids is! List || !ids.every(slot.params.containsKey)) return const [];
    return ids.whereType<String>().toList();
  }

  bool _ownSwitchesReady(FxSlot slot, List<String> ids) =>
      engine.connected &&
      !slot.kept &&
      _allowed(slot) &&
      !app.fxPresetBusy(slot.target) &&
      (!slot.guarded ||
          app.fxSlotEditable(slot) &&
              ids.every((id) => slot.parameter(id) != null));

  Future<String?> _setOwnSwitches(
    FxSlot shown,
    List<String> ids,
    bool on,
  ) async {
    const changed = 'This was changed or locked on another device.';
    final session = engine.session;
    FxSlot? current() {
      final slot = _raw.where((s) => s.slot == shown.slot).firstOrNull;
      return !isDisposed &&
              engine.session == session &&
              slot != null &&
              slot.type == shown.type &&
              listEquals(_ownSwitches(slot), ids) &&
              _ownSwitchesReady(slot, ids)
          ? slot
          : null;
    }

    final before = current();
    if (before == null) return changed;
    final wereOn = {
      for (final id in ids)
        if (before.params[id]! >= 0.5) id,
    };
    final last = _takenOut[shown.slot];
    final taken = last?.session == session && last?.type == shown.type
        ? last!
        : null;
    final back = on && wereOn.isEmpty && taken != null
        ? taken.ids
        : ids.toSet();
    final whole = on ? back : {...wereOn, if (taken?.partly == true) ...taken!.ids};
    void keep({required bool partly}) => _takenOut[shown.slot] = (
      session: session,
      type: shown.type,
      ids: whole,
      partly: partly,
    );
    if (whole.isNotEmpty) keep(partly: true);
    for (final id in ids) {
      final slot = current();
      if (slot == null) return changed;
      if (!back.contains(id) || (slot.params[id]! >= 0.5) == on) continue;
      final value = on ? 1.0 : 0.0;
      if (!slot.guarded) {
        send(Cmds.fxParam(slot.slot, id, value));
        continue;
      }
      final result = await app.writeFxParameter(slot.parameter(id)!, value);
      if (result.error != null) return result.error;
    }
    if (on) {
      _takenOut.remove(shown.slot);
    } else if (whole.isNotEmpty) {
      keep(partly: false);
    }
    return null;
  }

  String _buttonName(FxSlot slot) {
    final type = slot.type.isEmpty ? '' : typeLabel(slot.type);
    return ['FX ${slot.slot}', if (type.isNotEmpty) type].join(' ');
  }

  ButtonTarget _nativeButton(
    DestinationControlVm control,
    String Function(bool allowed) limited,
  ) {
    final reason = destinationControlIsCurrent(control)
        ? null
        : limited(
            app.accessFamilyAllowed(AccessFamily.fx) &&
                app.accessTargetAllowed(control.target),
          );
    final key = '${control.target}/${control.id}';
    if (control.canTapTempo) {
      return ButtonTarget(
        ButtonKind.tap,
        key,
        control.destinationName,
        place: control.targetLabel,
        reason: reason,
        act: () => tapDestinationControl(control),
      );
    }
    return ButtonTarget(
      ButtonKind.effect,
      key,
      [
        '${control.targetLabel} ${control.label}',
        ?control.targetName,
      ].join(', '),
      label: control.label,
      place: control.targetLabel,
      mutes: control.isMute,
      on: control.valueLabel == null ? null : control.value == 1,
      reason: reason,
      act: () => setDestinationControl(control, control.value == 1 ? 0 : 1),
    );
  }

  @override
  int get controlAccessEpoch => app.controlAccessEpoch;

  @override
  Object get controlSession => (
    engine.driver,
    engine.session,
    engine.connected,
    engine.nativeProofRevision,
  );

  @override
  bool get stateControlsSupported =>
      _globalAccessAllowed && engine.fxStateControls;

  bool get _nativeRack => engine.fxAsControls;

  @override
  List<DestinationControlVm> get destinationControls {
    final native = _nativeRack;
    // A supplemental slot mode belongs in the existing slot detail. Keep it
    // off the card list even while the rack's initial FX event is pending.
    return List.unmodifiable(
      engine.destinationControls.where(
        (control) =>
            control.surface == 'fx' && (native || control.id != 'insert_mode'),
      ),
    );
  }

  @override
  bool destinationControlIsCurrent(DestinationControlVm control) =>
      !app.fxPresetBusy(control.target) &&
      app.destinationControlIsCurrent(control);
  @override
  Future<String?> setDestinationControl(
    DestinationControlVm control,
    double value,
  ) => destinationControlIsCurrent(control)
      ? app.setDestinationControl(control, value)
      : Future.value('FX settings are changing. Reopen this control.');

  @override
  FxPresetTarget? captureFxPresetTarget(String target) =>
      app.captureFxPresetTarget(target);
  @override
  String? fxPresetTargetError(FxPresetTarget target) =>
      app.fxPresetTargetError(target);
  @override
  String? fxPresetCaptureError(FxPresetTarget target) =>
      app.fxPresetCaptureError(target);
  @override
  String? resetFxError(FxPresetTarget target) => app.resetFxError(target);
  @override
  Future<String?> resetFx(FxPresetTarget target) => app.resetFx(target);
  @override
  Future<PresetList<FxPreset>> loadFxPresets(FxPresetTarget target) =>
      app.loadFxPresets(target);
  @override
  Future<String?> saveFxPreset(FxPresetTarget target, String name) =>
      app.saveFxPreset(target, name);
  @override
  Future<String?> renameFxPreset(
    FxPresetTarget target,
    String id,
    String name,
  ) => app.renameFxPreset(target, id, name);
  @override
  Future<String?> deleteFxPreset(FxPresetTarget target, String id) =>
      app.deleteFxPreset(target, id);
  @override
  String? copyFxPreset(FxPresetTarget target) => app.copyFxPreset(target);
  @override
  bool canPasteFxPreset(FxPresetTarget target) => app.canPasteFxPreset(target);
  @override
  Future<String?> recallFxPreset(FxPresetTarget target, FxPreset preset) =>
      app.recallFxPreset(target, preset);
  @override
  Future<String?> pasteFxPreset(FxPresetTarget target) =>
      app.pasteFxPreset(target);

  @override
  Future<String?> tapDestinationControl(DestinationControlVm control) async {
    if (isDisposed ||
        !control.canTapTempo ||
        !destinationControlIsCurrent(control)) {
      return 'Connection or setting changed. Reopen this control.';
    }
    if (_tapSession != engine.session) {
      _tapSession = engine.session;
      _tapTimes.clear();
      _tapWrites.clear();
    }
    final key =
        '${engine.session}/${control.epoch}/${control.target}/${control.id}'
        '/${control.targetName}/${control.min}/${control.max}/${control.unit}';
    final now = _tapClock.elapsedMilliseconds * 1000;
    final previous = _tapTimes[key];
    _tapTimes[key] = now;
    if (previous == null) return null;
    final value = control.valueForTapPeriod(now - previous);
    // A long pause starts a new pair. Keep recording taps during a write
    // so the next accepted interval never includes a skipped beat.
    if (value == null || !_tapWrites.add(key)) return null;
    try {
      return await setDestinationControl(control, value);
    } finally {
      _tapWrites.remove(key);
    }
  }

  @override
  void dispose() {
    app.removeListener(_syncTapContext);
    _tapClock.stop();
    _tapTimes.clear();
    _tapWrites.clear();
    for (final m in _meters.values) {
      m.dispose();
    }
    super.dispose();
  }

  List<FxSlot> get _raw => engine.fx;

  @override
  // A provider-native catalogue owns the rack presentation, including sim.
  // Keep legacy numbered/design racks for providers without that contract.
  List<FxSlotVm> get slots {
    if (_nativeRack) return const [];
    final modes = {
      for (final control in engine.destinationControls)
        if (control.surface == 'fx' && control.id == 'insert_mode')
          control.target: control,
    };
    return [
      for (final s in _raw)
        FxSlotVm(
          slot: s.slot,
          revision: s.algorithm,
          name: 'FX ${s.slot}',
          type:
              _typeMetadata(s.type)?['id'] as String? ??
              (s.type.isEmpty ? '-' : s.type),
          on: s.on,
          bypass: s.bypass,
          ret: s.returnLabel,
          meter: s.returnMeter == null || s.returnMeter!.isEmpty
              ? null
              : app.outputMeterFor(s.returnMeter!),
          processorMeters: {
            for (final tap in FxMeterTap.values)
              if (tap.resolve(s.controlTarget, engine.outputMeterTargets)
                  case final target?)
                tap: app.outputMeterFor(target),
          },
          mode: modes[s.controlTarget],
          effect: _effectSwitch(s),
          presetTarget: _typeMetadata(s.type)?['number'] is int
              ? s.target
              : null,
        ),
    ];
  }

  @override
  int get selected => _sel.clamp(0, _raw.isEmpty ? 0 : _raw.length - 1);

  /// The mixer's number of the open effect.
  int? get slot => _cur?.slot;

  @override
  String? get typeGuard {
    final guard = _cur?.guard;
    return guard == null ? null : jsonEncode(guard);
  }

  @override
  bool get typeFixed => engine.fxFixedTypes;

  @override
  List<String> get typeOptions =>
      !_globalAccessAllowed ||
          engine.clientPolicy?.allowRecall == false ||
          engine.fxFixedTypes ||
          (_cur?.guarded == true && !app.fxTypeEditable(_cur!))
      ? const []
      : [
          for (final type in engine.fxTypes)
            if (type['slots'] is! List ||
                (type['slots'] as List).contains(_cur?.slot))
              (type['id'] ?? type['label']) as String,
        ];

  final _typed = <Object>{};

  @override
  bool get typeShown {
    if (!_globalAccessAllowed ||
        engine.clientPolicy?.allowRecall == false ||
        engine.fxFixedTypes) {
      return false;
    }
    final slot = (engine.driver, engine.linkIp, _cur?.target);
    // A mixer that is silent for a moment takes back what the choice needs.
    if (typeOptions.isNotEmpty) _typed.add(slot);
    return _typed.contains(slot);
  }

  Map<String, dynamic>? _typeMetadata(String type) {
    for (final metadata in engine.fxTypes) {
      final id = metadata['id'] as String?;
      final label = metadata['label'] as String?;
      if (id?.toLowerCase() == type.toLowerCase() ||
          label?.toLowerCase() == type.toLowerCase()) {
        return metadata;
      }
    }
    return null;
  }

  @override
  String typeLabel(String type) => type == _emptyType
      ? 'No effect'
      : _typeMetadata(type)?['label'] as String? ?? type;

  String _parameterText(double normalized, Map<String, dynamic>? metadata) {
    final hall = fxPositionScale(engine.driver, metadata);
    if (hall != null) return hall.text(hall.position(normalized));
    final choices = metadata?['choices'];
    if (choices is List && choices.isNotEmpty) {
      final index = (normalized * (choices.length - 1)).round().clamp(
        0,
        choices.length - 1,
      );
      final choice = choices[index];
      if (choice is Map && choice['label'] is String) {
        return _choiceText(choice['label'] as String, metadata);
      }
    }
    final min = (metadata?['min'] as num?)?.toDouble();
    final max = (metadata?['max'] as num?)?.toDouble();
    if (min == null ||
        max == null ||
        !min.isFinite ||
        !max.isFinite ||
        max == min) {
      return '${(normalized * 100).toStringAsFixed(0)}%';
    }
    final scale = metadata?['scale'];
    if (scale != 'lin' && scale != 'log' || scale == 'log' && min <= 0) {
      return '${(normalized * 100).toStringAsFixed(0)}%';
    }
    final value = scale == 'log'
        ? min * math.pow(max / min, normalized)
        : min + (max - min) * normalized;
    final unit = metadata?['unit'] as String? ?? '';
    if (unit == 'Hz' && value >= 1000) {
      return '${(value / 1000).toStringAsFixed(value < 10000 ? 2 : 1)} kHz';
    }
    final size = value.abs();
    final decimals = metadata?['whole'] == true || size >= 100
        ? 0
        : switch (unit) {
            '%' || '°' => 0,
            'Hz' => size < 10 ? 2 : 0,
            'ms' => size < 1
                ? 2
                : size < 10
                ? 1
                : 0,
            's' => size < 10 ? 2 : 1,
            '' when scale == 'log' && max <= 10 => 2,
            '' when max - min >= 19 => 0,
            _ => 1,
          };
    final fixed = value.toStringAsFixed(decimals);
    // A small negative value must not read "-0".
    final text = double.parse(fixed) == 0 ? fixed.replaceFirst('-', '') : fixed;
    return unit.isEmpty
        ? text
        : '$text${unit == '%' || unit == '°' ? '' : ' '}$unit';
  }

  /// A choice that is a number gets its unit: "1k5" in Hz reads "1.5 kHz".
  String _choiceText(String label, Map? metadata) {
    final unit = metadata?['unit'] as String? ?? '';
    final number = RegExp(r'^(\d+(?:\.\d+)?)(?:(k)(\d*))?$').firstMatch(label);
    if (unit.isEmpty || number == null) return label;
    if (number[2] == null) return '$label $unit';
    final rest = number[3]!;
    return '${number[1]}${rest.isEmpty ? '' : '.$rest'} k$unit';
  }

  FxSlot? get _cur =>
      _raw.isEmpty ? null : _raw[selected.clamp(0, _raw.length - 1)];

  @override
  List<String> get banks {
    final c = _cur;
    if (c == null || !_globalAccessAllowed) return const [];
    final params = _typeMetadata(c.type)?['params'] as List? ?? const [];
    final names = <String>{
      for (final p in params.whereType<Map>())
        if (p['bank'] case final String name when name.isNotEmpty) name,
    };
    return names.length > 1 ? names.toList() : const [];
  }

  @override
  String? get bank {
    final available = banks;
    return available.contains(_selectedBank)
        ? _selectedBank
        : available.firstOrNull;
  }

  @override
  void selectBank(String name) {
    if (name == bank || !banks.contains(name)) return;
    _endGesture();
    _selectedBank = name;
    notifyListeners();
  }

  @override
  bool get canLinkBanks =>
      _cur?.pairScope != null && banks.length == 2 && app.fxSlotEditable(_cur!);

  @override
  bool get banksLinked => _linkedBanks;

  @override
  void toggleBankLink() {
    if (!canLinkBanks) return;
    _endGesture();
    _linkedBanks = !_linkedBanks;
    notifyListeners();
  }

  @override
  void closeEditor() {
    _linkedBanks = false;
    _endGesture();
  }

  void _endGesture() {
    _editEpoch++;
    _tempo = null;
    _tapStart = null;
  }

  // Each drag holds its initial callback. Keep just the last requested
  // detent while one edit is in flight and only advance on its own receipt.
  Future<String?> Function(double) _writer(
    FxParameter start,
    int steps,
    FxPair? pair,
  ) {
    final epoch = _editEpoch;
    final access = controlAccessEpoch;
    var before = start;
    double? latest;
    var busy = false;
    var stopped = false;
    final moved = Stopwatch()..start();
    // The last position still goes to its own slot after another one is opened.
    FxSlot? own() =>
        _raw.where((s) => s.slot == start.algorithm.slot).firstOrNull;
    return (double value) async {
      if (epoch != _editEpoch) return null;
      if (stopped || !value.isFinite || value < 0 || value > 1) return null;
      latest = (value * steps).round() / steps;
      moved.reset();
      if (busy) return null;
      busy = true;
      try {
        var tried = 0;
        while (latest != null) {
          if (isDisposed ||
              access != controlAccessEpoch ||
              own()?.algorithm != before.algorithm) {
            stopped = true;
            return null;
          }
          final desired = latest!;
          latest = null;
          final result = await app.writeFxParameter(
            before,
            desired,
            paired: pair,
          );
          final applied = result.applied;
          if (applied == null) {
            // The newest position goes out once the mixer shows that nobody
            // else changed the setting.
            tried++;
            if (tried < ps.moveTries &&
                moved.elapsedMilliseconds < ps.lateMoveMs) {
              await Future<void>.delayed(
                Duration(milliseconds: ps.moveRetryMs * tried),
              );
              final row = isDisposed ? null : own();
              final now = row?.parameter(before.id);
              final other = pair == null ? null : row?.pairFor(before.id);
              final held = {fxWireValue(before.value), fxWireValue(desired)};
              if (now != null &&
                  now.algorithm == before.algorithm &&
                  held.contains(fxWireValue(now.value)) &&
                  (pair == null ||
                      other != null &&
                          held.contains(fxWireValue(other.other.value)))) {
                before = now;
                pair = other;
                latest ??= desired;
                continue;
              }
            }
            stopped = true;
            return result.error;
          }
          tried = 0;
          before = applied;
          pair = result.paired;
        }
        return null;
      } finally {
        busy = false;
      }
    };
  }

  @override
  List<FxKnobVm> get knobs {
    final c = _cur;
    if (c == null || !_globalAccessAllowed || c.type == _emptyType) {
      return const [];
    }
    final definitions = <String, Map<String, dynamic>>{
      for (final parameter
          in _typeMetadata(c.type)?['params'] as List? ?? const [])
        if (parameter is Map<String, dynamic> && parameter['id'] is String)
          parameter['id'] as String: parameter,
    };
    final unknownIds =
        c.params.keys.where((id) => !definitions.containsKey(id)).toList()
          ..sort();
    // One switch for the whole effect is above the settings already.
    final own = _insertOf(c) == null ? _ownSwitches(c) : const <String>[];
    final shownAbove = own.length == 1 ? own.single : null;
    final selectedBank = bank;
    final editable = !c.guarded || app.fxSlotEditable(c);
    final ids = [
      for (final id in definitions.keys)
        if (c.params.containsKey(id) &&
            id != shownAbove &&
            (selectedBank == null ||
                definitions[id]?['bank'] == null ||
                definitions[id]?['bank'] == selectedBank))
          id,
      ...unknownIds,
    ];
    FxKnobVm makeKnob(String id) {
      final meta = definitions[id];
      // A setting that the list of this effect does not name.
      final number = RegExp(r'^[a-z_]*?0*(\d+)$').firstMatch(id)?[1];
      final name =
          meta?['label'] as String? ??
          (number == null ? id.replaceAll('_', ' ') : 'Setting $number');
      final normalized = c.params[id]!.clamp(0.0, 1.0);
      final choices = (meta?['choices'] as List? ?? const [])
          .whereType<Map>()
          .map((v) => _choiceText(v['label']?.toString() ?? '', meta))
          .toList();
      final rawMin = (meta?['min'] as num?)?.toDouble();
      final rawMax = (meta?['max'] as num?)?.toDouble();
      final scale = meta?['scale'];
      final hall = fxPositionScale(engine.driver, meta);
      final nativeDefault = meta?['default'];
      final valid =
          rawMin != null &&
          rawMax != null &&
          rawMin.isFinite &&
          rawMax.isFinite &&
          rawMax > rawMin &&
          (hall != null || scale == 'lin' || scale == 'log' && rawMin > 0);
      final min = choices.isNotEmpty
          ? 0.0
          : valid
          ? rawMin
          : 0.0;
      final max = choices.isNotEmpty
          ? (choices.length - 1).toDouble()
          : valid
          ? rawMax
          : 100.0;
      final value = hall != null
          ? hall.display(hall.position(normalized))
          : choices.isNotEmpty
          ? (normalized * max).roundToDouble()
          : valid && scale == 'log'
          ? min * math.pow(max / min, normalized)
          : min + (max - min) * normalized;
      final before = c.parameter(id);
      final pair = _linkedBanks ? c.pairFor(id) : null;
      final steps = hall?.steps ?? (choices.length - 1);
      final edit =
          before != null &&
              editable &&
              steps > 0 &&
              (!_linkedBanks || pair != null)
          ? _writer(before, steps, pair)
          : null;
      return FxKnobVm(
        id: id,
        revision: (before, pair, _editEpoch),
        enabled: !c.guarded || edit != null,
        edit: edit,
        label: name,
        nativeLabel: definitions[id]?['native_label'] as String?,
        entryTitle: hall != null && hall.unit.isNotEmpty
            ? '$name (${hall.unit})'
            : choices.isEmpty && valid && '${meta?['unit'] ?? ''}'.isNotEmpty
            ? '$name (${meta?['unit']})'
            : null,
        min: 0,
        max: 1,
        value: hall != null
            ? hall.position(normalized) / hall.steps
            : c.params[id]!.clamp(0.0, 1.0),
        text: _parameterText(normalized, meta),
        textAt: (at) => hall != null
            ? hall.text((at * hall.steps).round())
            : _parameterText(at, meta),
        entryMin: hall?.min ?? min,
        entryMax: hall?.max ?? max,
        entryValue: value,
        numericEntry: hall == null || choices.isNotEmpty
            ? null
            : () => (
                initial: hall.entryText(hall.position(normalized)),
                range: '${hall.entryText(0)} … ${hall.entryText(hall.steps)}',
              ),
        choices: choices,
        increment: steps > 0 && (c.guarded || hall != null) ? 1 / steps : 0.01,
        resetFraction:
            hall != null &&
                nativeDefault is num &&
                nativeDefault.isFinite &&
                nativeDefault >= 0 &&
                nativeDefault <= 1
            ? nativeDefault.toDouble()
            : null,
        normalize: (value) => max == min
            ? 0
            : hall != null
            ? hall.entry(value)
            : choices.isEmpty && valid && scale == 'log'
            ? math.log(value / min) / math.log(max / min)
            : (value - min) / (max - min),
      );
    }

    return [for (final id in ids) makeKnob(id)];
  }

  @override
  bool get tapVisible => tapTarget != null;

  @override
  String? get tapTarget => _tapBinding?.id;

  String? _tapTargetOf(FxSlot slot) {
    final id = _typeMetadata(slot.type)?['tap_target'];
    return id is String && slot.params.containsKey(id) ? id : null;
  }

  ({String id, FxTapSequence sequence})? get _tapBinding =>
      _tapBindingOf(_cur, linked: _linkedBanks);

  ({String id, FxTapSequence sequence})? _tapBindingOf(
    FxSlot? c, {
    required bool linked,
  }) {
    if (c == null ||
        linked ||
        !_allowed(c) ||
        !engine.connected ||
        engine.clientPolicy?.allowRecall == false) {
      return null;
    }
    final metadata = _typeMetadata(c.type);
    final id = _tapTargetOf(c);
    if (id == null) return null;
    if (c.guarded && (c.parameter(id) == null || !app.fxSlotEditable(c))) {
      return null;
    }
    final params = metadata?['params'];
    if (params is! List) return null;
    final param = params
        .whereType<Map>()
        .where((p) => p['id'] == id)
        .singleOrNull;
    final sequence = fxTapSequence(engine.driver, param);
    return sequence == null ? null : (id: id, sequence: sequence);
  }

  @override
  String get tapLabel => 'Tap';

  @override
  ValueNotifier<double> meterOf(int slot) {
    final n = _meters.putIfAbsent(slot, () => ValueNotifier(double.nan));
    n.value = _levelOf(slot);
    return n;
  }

  double _levelOf(int slot) {
    final i = _raw.indexWhere((s) => s.slot == slot);
    if (i < 0 || !engine.connected || engine.meters.isEmpty) return double.nan;
    final level = _raw[i].level;
    return level.isFinite ? level.clamp(0.0, 1.0) : double.nan;
  }

  /// Publish telemetry after the shell's single engine drain.
  void syncMeters() => _syncTapContext();

  void _syncTapContext() {
    if (isDisposed) return;
    final context = (
      engine.driver,
      engine.session,
      engine.connected,
      _cur?.slot,
      _cur?.type,
      _cur?.algorithm,
      _cur?.pairScope,
      engine.clientId,
      app.controlAccessEpoch,
      _globalAccessAllowed,
      engine.clientPolicy?.allowRecall,
      _cur?.guarded == true && app.fxSlotEditable(_cur!),
    );
    if (_legacyTapContext != context) {
      _legacyTapContext = context;
      _selectedBank = null;
      closeEditor();
    }
    for (final e in _meters.entries) {
      e.value.value = _levelOf(e.key);
    }
  }

  Object? _shownSlot;

  @override
  void showSlot(int? slot) {
    if (isDisposed || !engine.connected) return;
    final shown = (engine.session, slot);
    if (_shownSlot == shown || _shownSlot == null && slot == null) return;
    _shownSlot = shown;
    app.focusEffect(slot);
  }

  @override
  void selectSlot(int slot) {
    final i = _raw.indexWhere((s) => s.slot == slot);
    closeEditor();
    _sel = i < 0 ? slot : i;
    _syncTapContext();
    notifyListeners();
  }

  @override
  Future<String?> setType(String type, String? guard) async {
    final c = _cur;
    if (engine.fxFixedTypes) return 'Effect types are fixed on this mixer.';
    if (c == null ||
        guard != typeGuard ||
        !_globalAccessAllowed ||
        app.fxPresetBusy(c.target) ||
        !engine.connected ||
        !typeOptions.contains(type)) {
      return 'FX slot changed. Reopen the picker.';
    }
    closeEditor();
    if (c.guarded) {
      final result = app.replaceFxType(c, type);
      notifyListeners();
      final error = await result;
      if (!isDisposed) notifyListeners();
      return error;
    }
    send(Cmds.fxSetType(c.slot, type));
    return null;
  }

  @override
  void setParam(String id, double value) {
    final c = _cur;
    if (c == null ||
        c.guarded ||
        c.kept ||
        app.fxPresetBusy(c.target) ||
        !_globalAccessAllowed ||
        !engine.connected ||
        !value.isFinite ||
        value < 0 ||
        value > 1 ||
        !c.params.containsKey(id)) {
      return;
    }
    final params = _typeMetadata(c.type)?['params'] as List? ?? const [];
    final position = params
        .whereType<Map>()
        .where((param) => param['id'] == id)
        .map((param) => fxPositionScale(engine.driver, param))
        .firstOrNull;
    final canonical = position != null
        ? (value * position.steps).round() / position.steps
        : value;
    send(Cmds.fxParam(c.slot, id, canonical));
  }

  @override
  void setOn(bool on) {
    final c = _cur;
    if (c != null) _setOn(c, on);
  }

  void _setOn(FxSlot slot, bool on) {
    if (!_allowed(slot) || !engine.fxStateControls) return;
    send(Cmds.fxOn(slot.slot, on));
  }

  @override
  void setBypass(bool bypass) {
    final c = _cur;
    if (c == null || !stateControlsSupported) return;
    send(Cmds.fxBypass(c.slot, bypass));
  }

  @override
  Future<String?> tap() async {
    if (isDisposed) return null;
    _syncTapContext();
    final binding = _tapBinding;
    if (binding == null) {
      _tempo = null;
      return null;
    }
    final now = _tapClock.elapsedMilliseconds;
    // Keep time during readback without dispatching a second write against
    // the previous revision. Only our own receipt can advance the guard.
    if (_tempo != null && identical(_tempo, _pendingTempo)) {
      _tempo!.tap(now);
      return null;
    }
    final before = _cur!.parameter(binding.id);
    if (before != _tapStart) _tempo = null;
    _tapStart = before;
    final sequence = _tempo ??= binding.sequence;
    final value = sequence.tap(now);
    if (value == null) return null;
    if (before == null) {
      setParam(binding.id, value);
      return null;
    }
    _pendingTempo = sequence;
    try {
      final result = await app.writeFxParameter(before, value);
      if (isDisposed || !identical(_tempo, sequence)) return null;
      _tapStart = result.applied;
      if (result.error != null) _tempo = null;
      return result.error;
    } finally {
      if (identical(_pendingTempo, sequence)) _pendingTempo = null;
    }
  }
}
