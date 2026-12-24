part of 'app_store.dart';

abstract interface class _AppStoreFxPresetsContract implements FxPresetStore {
  void _receiveFxPresetResult(Map<String, dynamic> event);
  bool _refuseFxPreset(String id, String message);
  bool fxPresetBusy(String target);
}

mixin _AppStoreFxPresets on _AppStoreContext {
  final FxPresetLibrary _fxLibrary = FxPresetLibrary();
  final Expando<bool> _fxTargets = Expando<bool>();
  final Map<String, Completer<String?>> _fxRequests = {};
  final Set<String> _fxBusy = {};
  FxPreset? _fxClipboard;
  int _fxSequence = 0;

  @override
  bool fxPresetBusy(String target) => _fxBusy.contains(target);

  List<DestinationControlVm> _fxRows(String target) => engine
      .destinationControls
      .where((r) => r.target == target && r.surface == 'fx')
      .toList();

  /// A numbered slot has no rows of its own for the effect and its values.
  FxPresetSlot? _fxNumbered(String target) {
    final slot = engine.fx
        .where((s) => s.target == target)
        .singleOrNull;
    final type = engine.fxTypes
        .where((t) => t['id'] == slot?.type)
        .singleOrNull;
    final effect = type?['number'];
    if (slot == null || effect is! int) return null;
    final epoch = slot.guarded ? slot.algorithm?.epoch : engine.syncEpoch;
    if (epoch == null) return null;
    final Object? fields = slot.guarded
        ? (slot.guard as Map)['preset_fields']
        : [
            for (final param in type?['params'] as List? ?? const [])
              (param as Map)['id'] as String,
          ];
    return (
      target: target,
      epoch: epoch,
      slot: slot.slot,
      algorithm: slot.type,
      effect: effect,
      guard: slot.guard,
      params: Map.unmodifiable(slot.params),
      fields: fields is List ? List.unmodifiable(fields.cast<String>()) : const [],
    );
  }

  @override
  FxPresetTarget? captureFxPresetTarget(String target) {
    final rows = _fxRows(target);
    final slot = rows.any((r) => r.id == 'algorithm')
        ? null
        : _fxNumbered(target);
    if (rows.isEmpty && slot == null) return null;
    final captured = slot != null
        ? FxPresetTarget.numbered(
            engine.driver,
            engine.session,
            controlAccessEpoch,
            slot,
          )
        : FxPresetTarget(
            engine.driver,
            engine.session,
            controlAccessEpoch,
            rows,
          );
    _fxTargets[captured] = true;
    return fxPresetTargetError(captured) == null ? captured : null;
  }

  @override
  String? fxPresetTargetError(FxPresetTarget target) {
    if (_fxTargets[target] != true ||
        _presetDisposed ||
        !_online ||
        !engine.connected ||
        locked ||
        target.driver != engine.driver ||
        target.session != engine.session ||
        target.accessEpoch != controlAccessEpoch ||
        !accessFamilyAllowed(AccessFamily.fx) ||
        !accessTargetAllowed(target.target)) {
      return 'The effect or your access changed. Open the presets again.';
    }
    if (_fxBusy.contains(target.target)) return 'The last FX change is still on its way.';
    if (target.slot case final slot?) {
      final now = engine.fx.where((s) => s.slot == slot.slot).singleOrNull;
      if (now?.kept == true) return 'Waiting for the values of this effect.';
      return now == null ||
              now.type != slot.algorithm ||
              now.target != slot.target ||
              jsonEncode(now.guard) != jsonEncode(slot.guard) ||
              !mapEquals(now.params, slot.params) ||
              (now.guarded
                  ? !fxTypeEditable(now)
                  : engine.clientPolicy?.allowRecall == false)
          ? 'FX settings changed. Reopen presets.'
          : null;
    }
    final rows = _fxRows(target.target);
    if (!listEquals(rows, target.controls)) {
      return 'FX settings changed. Reopen presets.';
    }
    final selectors = rows
        .where((r) => r.id == 'algorithm' && r.preset)
        .toList();
    if (selectors.length != 1 ||
        !destinationControlIsCurrent(selectors.single) ||
        selectors.single.authority != 'verified' ||
        selectors.single.revision == null ||
        selectors.single.generation == null) {
      return 'Wait until the mixer has been read.';
    }
    return null;
  }

  @override
  String? fxPresetCaptureError(FxPresetTarget target) {
    final error = fxPresetTargetError(target);
    if (error != null) return error;
    if (target.slot case final slot?) {
      return slot.fields.isEmpty ||
              slot.fields.any((id) => !slot.params.containsKey(id))
          ? 'This effect has no values to store.'
          : null;
    }
    final fields = target.controls.where((r) => r.preset).toList();
    if (fields.length < 2 ||
        !fields.any((r) => r.id == 'algorithm') ||
        fields.any(
          (r) =>
              !destinationControlIsCurrent(r) ||
              r.authority != 'verified' ||
              r.revision == null ||
              r.generation == null,
        )) {
      return 'The mixer has not sent all FX values. Wait until it has been read.';
    }
    return null;
  }

  @override
  String? resetFxError(FxPresetTarget target) {
    final error = fxPresetTargetError(target);
    if (error != null) return error;
    if (target.slot case final slot?) {
      return slot.guard == null
          ? 'The default values of this effect are not known.'
          : fxPresetCaptureError(target);
    }
    if (!engine.fxResetTargets.contains(target.target)) {
      return 'This effect has no reset values.';
    }
    return null;
  }

  @override
  Future<String?> resetFx(FxPresetTarget target) async {
    final error = resetFxError(target);
    if (error != null) return error;
    return _runFxTransaction(target, (id) => Cmds.fxReset(id, target), 'reset');
  }

  FxPresetValues _fxValues(FxPresetTarget target) {
    if (target.slot case final slot?) {
      return FxPresetValues(slot.effect, {
        for (final id in slot.fields) id: slot.params[id]!,
      });
    }
    return FxPresetValues(
      target.controls.firstWhere((r) => r.id == 'algorithm').value!.toInt(),
      {
        for (final r in target.controls)
          if (r.preset && r.id != 'algorithm') r.id: r.value!,
      },
    );
  }

  void _requireFxTarget(FxPresetTarget target) {
    final error = fxPresetTargetError(target);
    if (error != null) throw StateError(error);
  }

  @override
  Future<PresetList<FxPreset>> loadFxPresets(FxPresetTarget target) async {
    _requireFxTarget(target);
    final rows = await _fxLibrary.load();
    _requireFxTarget(target);
    bool ours(FxPreset preset) => preset.driver == target.driver;
    final own = presetsThatFit(rows, fits: ours, sameMixer: ours);
    return (
      fit: [...engine.factoryFxPresets.where(ours), ...own.fit],
      others: own.others,
    );
  }

  @override
  Future<String?> saveFxPreset(FxPresetTarget target, String name) async {
    try {
      _requireFxTarget(target);
      final unavailable = fxPresetCaptureError(target);
      if (unavailable != null) return unavailable;
      final error = fxPresetNameError(name);
      if (error != null) return error;
      final preset = FxPreset(
        id: 'fx-${DateTime.now().microsecondsSinceEpoch}-${++_fxSequence}',
        name: name.trim(),
        driver: target.driver,
        values: _fxValues(target),
      );
      await _fxLibrary.mutate((rows) {
        final unavailable = fxPresetCaptureError(target);
        if (unavailable != null) throw StateError(unavailable);
        rows.add(preset);
      });
      return null;
    } catch (e) {
      return plainError(e);
    }
  }

  @override
  Future<String?> renameFxPreset(
    FxPresetTarget target,
    String id,
    String name,
  ) async {
    try {
      final error = fxPresetNameError(name);
      if (error != null) return error;
      await _fxLibrary.mutate((rows) {
        _requireFxTarget(target);
        final index = rows.indexWhere(
          (r) => r.id == id && r.driver == target.driver,
        );
        if (index < 0) throw StateError('This preset is gone.');
        final old = rows[index];
        rows[index] = FxPreset(
          id: old.id,
          name: name.trim(),
          driver: old.driver,
          values: old.values,
        );
      });
      return null;
    } catch (e) {
      return plainError(e);
    }
  }

  @override
  Future<String?> deleteFxPreset(FxPresetTarget target, String id) async {
    try {
      await _fxLibrary.mutate((rows) {
        _requireFxTarget(target);
        if (!rows.any((r) => r.id == id && r.driver == target.driver)) {
          throw StateError('This preset is gone.');
        }
        rows.removeWhere((r) => r.id == id && r.driver == target.driver);
      });
      return null;
    } catch (e) {
      return plainError(e);
    }
  }

  @override
  String? copyFxPreset(FxPresetTarget target) {
    final error = fxPresetCaptureError(target);
    if (error != null) return error;
    _fxClipboard = FxPreset(
      id: 'clipboard',
      name: 'Copied FX',
      driver: target.driver,
      values: _fxValues(target),
    );
    notifyListeners();
    return null;
  }

  @override
  bool canPasteFxPreset(FxPresetTarget target) =>
      _fxClipboard?.driver == target.driver &&
      fxPresetTargetError(target) == null;

  @override
  Future<String?> pasteFxPreset(FxPresetTarget target) async {
    final preset = _fxClipboard;
    if (preset == null || preset.driver != target.driver) {
      return 'Copy the FX from this mixer first.';
    }
    return recallFxPreset(target, preset);
  }

  @override
  Future<String?> recallFxPreset(FxPresetTarget target, FxPreset preset) async {
    final error = fxPresetTargetError(target);
    if (error != null) return error;
    if (preset.driver != target.driver) return 'This FX preset is for another mixer.';
    // Revalidate primitives locally; exact field set/domains are provider-owned.
    try {
      FxPresetValues.fromJson(preset.values.toJson());
    } catch (e) {
      return plainError(e);
    }
    return _runFxTransaction(
      target,
      (id) => Cmds.fxPreset(id, target, preset.values),
      'recall',
    );
  }

  Future<String?> _runFxTransaction(
    FxPresetTarget target,
    String Function(String id) command,
    String action,
  ) async {
    final id = 'fx-${engine.session}-${++_fxSequence}';
    final done = Completer<String?>();
    _fxRequests[id] = done;
    _fxBusy.add(target.target);
    notifyListeners();
    try {
      await _command(_clientId, command(id));
      final result = await done.future.timeout(
        const Duration(seconds: 15),
        onTimeout: () => 'The mixer did not send all FX values. Check the mixer.',
      );
      if (_presetDisposed ||
          target.driver != engine.driver ||
          target.session != engine.session ||
          target.accessEpoch != controlAccessEpoch ||
          !engine.connected ||
          !accessFamilyAllowed(AccessFamily.fx) ||
          !accessTargetAllowed(target.target)) {
        return 'The connection or your access changed. Check the mixer.';
      }
      return result;
    } catch (e) {
      return '${failed('FX $action failed.', e)} Check the mixer.';
    } finally {
      _fxRequests.remove(id);
      _fxBusy.remove(target.target);
      if (!_presetDisposed) notifyListeners();
    }
  }

  @override
  void _receiveFxPresetResult(Map<String, dynamic> event) {
    if (event['epoch'] != engine.syncEpoch) return;
    final done = _fxRequests[event['request_id']];
    if (done == null || done.isCompleted) return;
    done.complete(
      event['accepted'] == true
          ? null
          : switch (event['message']) {
              final String said => plainMessage(said),
              _ => 'The mixer did not send the FX values. Check the mixer.',
            },
    );
  }

  @override
  bool _refuseFxPreset(String id, String message) {
    final done = _fxRequests[id];
    if (done == null) return false;
    if (!done.isCompleted) done.complete(message);
    return true;
  }
}
