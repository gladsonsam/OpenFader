part of 'app_store.dart';

abstract interface class _AppStoreOutputPresetsContract {
  bool _outputPresetBusy(String target);
}

/// Output presets use the existing bounded local codec and storage. Input
/// parameter-plane recall is deliberately independent of destination DSP.
mixin _AppStoreOutputPresets on _AppStoreContext {
  final Expando<_OutputEditContext> _outputRelationships =
      Expando<_OutputEditContext>();
  final Expando<int> _outputPresetTargets = Expando<int>();
  final Expando<int> _outputDraftContexts = Expando<int>();
  ProcessorPreset? _outputClipboard;
  OutputPresetTarget? _outputRecall;
  int _outputRecallCancellation = 0;
  int _outputPresetSequence = 0;

  @override
  bool get hasOutputProcessorClipboard => _outputClipboard != null;
  @override
  bool _outputPresetBusy(String target) =>
      _outputRecall != null &&
      _outputScopesOverlap(_outputRecall!.target, target);

  @override
  OutputPresetTarget? captureOutputPresetTarget(String surface) =>
      _captureOutputTarget(surface);

  @override
  OutputPresetTarget? captureOutputGeqDraftTarget() =>
      _captureOutputTarget('output_geq', draft: true);

  OutputPresetTarget? _captureOutputTarget(
    String surface, {
    bool draft = false,
  }) {
    final target = outputProcessingTarget;
    final controls = outputProcessingControls
        .where((c) => c.target == target && c.surface == surface)
        .toList();
    if (target == null ||
        controls.isEmpty ||
        outputPresetKind(surface) == null) {
      return null;
    }
    final relationship = _captureOutputEdit(target, 'processing');
    if (relationship == null) return null;
    final captured = OutputPresetTarget(
      engine.session,
      engine.driver,
      target,
      surface,
      controls,
    );
    _outputRelationships[captured] = relationship;
    _observeOutputProcessingContext();
    _outputDraftContexts[captured] = _outputContextRevision;
    _outputPresetTargets[captured] = _presetGeneration;
    final error = draft
        ? outputGeqDraftTargetError(captured)
        : outputPresetTargetError(captured);
    return error == null ? captured : null;
  }

  String? _outputIdentityError(OutputPresetTarget target) {
    final relationship = _outputRelationships[target];
    if (relationship == null || !_outputEditCurrent(relationship)) {
      return 'Output relationship changed. Reopen output presets.';
    }
    if (!accessTargetAllowed(target.target) ||
        !accessFamilyAllowed(AccessFamily.masterDsp) ||
        (target.surface == 'output_geq' &&
            !target.controls.every(_accessDestinationAllowed))) {
      return 'Output processing is limited on this device.';
    }
    if (_presetDisposed ||
        !_online ||
        !engine.connected ||
        !engine.capsReady ||
        locked ||
        target.session != engine.session ||
        target.driver != engine.driver ||
        _outputPresetTargets[target] != _presetGeneration) {
      return 'Connection or permissions changed. Reopen output presets.';
    }
    return null;
  }

  String? _outputSnapshotError(
    OutputPresetTarget target,
    List<DestinationControlVm> snapshot,
  ) {
    final error = _outputIdentityError(target);
    if (error != null) return error;
    final live = engine.destinationControls
        .where((c) => c.target == target.target && c.surface == target.surface)
        .toList();
    if (snapshot.length != live.length ||
        snapshot.any(
          (c) =>
              c.revision == null || c.generation == null || !live.contains(c),
        )) {
      return 'Output processor changed. Reopen presets; no further settings were sent.';
    }
    return null;
  }

  String? _outputTargetReadyError(OutputPresetTarget target) {
    final error = _outputSnapshotError(target, target.controls);
    if (error != null) return error;
    if (_outputRecall != null || _destinationHasPending(target.target)) {
      return 'Wait for the current output changes to finish.';
    }
    return null;
  }

  @override
  String? outputPresetTargetError(OutputPresetTarget target) {
    final error = _outputTargetReadyError(target);
    if (error != null) return error;
    final kind = target.kind;
    final fields = target.controls.where((c) => c.preset).toList();
    if (kind == null ||
        fields.isEmpty ||
        fields.any((c) => !processorPresetField(kind, c.id))) {
      return 'This output processor does not advertise a supported preset surface.';
    }
    if (fields.any((c) => c.activeIn(target.controls) == null)) {
      return 'Output processor dependencies are unavailable or invalid.';
    }
    // Include dormant actual values in the witness even though they are not
    // saved as active parameters in the preset.
    if (target.controls.any((c) => !c.available || c.authority != 'verified')) {
      return 'Waiting for the mixer to provide all output processor settings.';
    }
    return null;
  }

  String? _outputDraftIdentityError(OutputPresetTarget target) {
    if (_outputDraftContexts[target] != _outputContextRevision ||
        outputProcessingTarget != target.target) {
      return 'Output selection or permissions changed. Reopen Graphic EQ.';
    }
    return null;
  }

  @override
  String? outputGeqDraftTargetError(OutputPresetTarget target) =>
      _outputDraftIdentityError(target) ??
      _outputTargetReadyError(target) ??
      outputGeqDraftError(target);

  @override
  void reportOutputEdit(String message) {
    if (!_presetDisposed) _reportControlNotice(message);
  }

  @override
  OutputEqEdit? captureOutputEqEdit(DestinationControlVm control) {
    final mode = outputEqSelector;
    if (mode == null ||
        mode.active == null ||
        (mode.active != OutputEqKind.graphic && mode.control != control) ||
        !destinationControlIsCurrent(control)) {
      return null;
    }
    final target = captureOutputGeqDraftTarget();
    if (target == null) return null;
    final snapshot = List.of(target.controls);
    final index = snapshot.indexOf(control);
    if (index < 0 || control.authority != 'verified') return null;
    final access = controlAccessEpoch;
    final locks = _outputLockRevision;
    final band = mode.control != control;
    var busy = false;
    var closed = false;
    const changed = 'EQ changed. Select again.';
    // The last step of a band still goes to its own output after another one
    // is opened.
    bool allowed() =>
        access == controlAccessEpoch &&
        locks == _outputLockRevision &&
        (band || _outputDraftIdentityError(target) == null);
    bool current() =>
        !closed &&
        allowed() &&
        _outputSnapshotError(target, snapshot) == null &&
        destinationControlIsCurrent(snapshot[index]) &&
        !_destinationHasPending(control.target);

    /// The rows as the mixer has them after a step that did not get through.
    /// Null when anything but the moved band differs, or when that one has a
    /// value from someone else.
    Future<List<DestinationControlVm>?> readAgain(double value, int tried) async {
      await Future<void>.delayed(Duration(milliseconds: ps.moveRetryMs * tried));
      if (!allowed() ||
          _outputIdentityError(target) != null ||
          _destinationHasPending(control.target)) {
        return null;
      }
      final live = engine.destinationControls
          .where((c) => c.target == target.target && c.surface == target.surface)
          .toList();
      final rows = [
        for (final old in snapshot)
          ...live.where((row) => row.sameSetting(old)).take(1),
      ];
      if (live.length != snapshot.length || rows.length != snapshot.length) {
        return null;
      }
      for (var i = 0; i < rows.length; i++) {
        final had = snapshot[i].value, has = rows[i].value;
        if (rows[i].authority != 'verified' ||
            has != had && (i != index || has != value)) {
          return null;
        }
      }
      return rows;
    }

    return (value) async {
      if (busy || !current()) {
        closed = true;
        return changed;
      }
      if (!snapshot[index].allowsValue(value)) return 'Unsupported EQ setting.';
      if (snapshot[index].value == value) return null;
      busy = true;
      late DestinationControlVm row;
      String? error;
      DestinationControlVm? confirmed;
      for (var tried = 1; ; tried++) {
        row = snapshot[index];
        confirmed = null;
        error = await _sendDestinationControl(
          row,
          value,
          guard: List.of(snapshot),
          onApplied: (applied) => confirmed = applied,
        );
        if (error == null || tried == ps.moveTries) break;
        // The answer got lost, or the step did.
        final rows = await readAgain(value, tried);
        if (rows == null) break;
        snapshot.setAll(0, rows);
        if (rows[index].value == value) {
          error = null;
          confirmed = rows[index];
          break;
        }
      }
      if (error != null ||
          confirmed == null ||
          !_sameOutputDomain(row, confirmed!)) {
        closed = true;
        return error ?? 'EQ readback changed. Check the mixer.';
      }
      snapshot[index] = confirmed!;
      busy = false;
      if (!current()) {
        closed = true;
        return changed;
      }
      return null;
    };
  }

  bool _outputCompatible(OutputPresetTarget target, ProcessorPreset preset) =>
      preset.driver == target.driver &&
      preset.family == target.surface &&
      preset.kind == target.kind;

  @override
  Future<List<ProcessorPreset>> loadOutputPresets(
    OutputPresetTarget target,
  ) async {
    final error = outputPresetTargetError(target);
    if (error != null) throw StateError(error);
    final presets = await _processorPresets.load();
    final changed = outputPresetTargetError(target);
    if (changed != null) throw StateError(changed);
    return List.unmodifiable(
      presets.where((p) => _outputCompatible(target, p)),
    );
  }

  ProcessorPreset _captureOutputProcessor(
    OutputPresetTarget target,
    String name,
  ) {
    final error =
        outputPresetTargetError(target) ?? validateProcessorPresetName(name);
    if (error != null) throw StateError(error);
    final fields = target.controls
        .where((c) => c.preset && c.activeIn(target.controls) == true)
        .toList();
    if (fields.any(
      (c) =>
          c.authority != 'verified' ||
          c.value == null ||
          !c.allowsValue(c.value!),
    )) {
      throw StateError(
        'Wait for verified mixer readback before saving or copying. Accepted values cannot substantiate a preset.',
      );
    }
    final now = DateTime.now();
    return ProcessorPreset(
      id: 'output-${now.microsecondsSinceEpoch}-${_outputPresetSequence++}',
      name: name.trim(),
      driver: target.driver,
      family: target.surface,
      kind: target.kind!,
      values: {for (final c in fields) c.id: c.value!},
      createdAt: now,
      updatedAt: now,
    );
  }

  @override
  Future<String?> saveOutputPreset(
    OutputPresetTarget target,
    String name,
  ) async {
    try {
      final preset = _captureOutputProcessor(target, name);
      await _processorPresets.save(preset);
      final changed = _outputIdentityError(target);
      return changed == null ? null : 'Preset saved on this device. $changed';
    } catch (error) {
      return 'Could not save preset. ${plainError(error)}';
    }
  }

  Future<ProcessorPreset> _findOutputPreset(
    OutputPresetTarget target,
    String id,
  ) async {
    final presets = await loadOutputPresets(target);
    return presets.firstWhere(
      (p) => p.id == id,
      orElse: () =>
          throw StateError('This preset is no longer in the library.'),
    );
  }

  @override
  Future<String?> renameOutputPreset(
    OutputPresetTarget target,
    String id,
    String name,
  ) async {
    try {
      await _findOutputPreset(target, id);
      final error =
          outputPresetTargetError(target) ?? validateProcessorPresetName(name);
      if (error != null) return error;
      await _processorPresets.rename(id, name);
      return null;
    } catch (error) {
      return 'Could not rename preset. ${plainError(error)}';
    }
  }

  @override
  Future<String?> deleteOutputPreset(
    OutputPresetTarget target,
    String id,
  ) async {
    try {
      await _findOutputPreset(target, id);
      final error = outputPresetTargetError(target);
      if (error != null) return error;
      await _processorPresets.delete(id);
      return null;
    } catch (error) {
      return 'Could not delete preset. ${plainError(error)}';
    }
  }

  @override
  String? copyOutputProcessor(OutputPresetTarget target) {
    try {
      _outputClipboard = _captureOutputProcessor(target, 'Copied processor');
      notifyListeners();
      return null;
    } catch (error) {
      return 'Could not copy processor. ${plainError(error)}';
    }
  }

  @override
  void cancelOutputPresetRecall() {
    _outputRecallCancellation++;
  }

  @override
  Future<ProcessorPresetResult> recallOutputPreset(
    OutputPresetTarget target,
    String? id,
  ) =>
      _applyOutputValues(target, id);

  @override
  Future<ProcessorPresetResult> applyOutputGeqDraft(
    OutputPresetTarget target,
    Map<String, double> gains,
  ) =>
      _applyOutputValues(target, null, draft: Map.unmodifiable(gains));

  Future<ProcessorPresetResult> _applyOutputValues(
    OutputPresetTarget target,
    String? id, {
    Map<String, double>? draft,
  }) async {
    final mode = target.surface == 'output_geq'
        ? mixerProviderPolicy(target.driver).outputEqSelector(target.controls)
        : null;
    String? draftIdentity() =>
        draft == null && mode == null ? null : _outputDraftIdentityError(target);
    final cancellation = _outputRecallCancellation;
    var total = 0;
    var confirmed = 0;
    var sent = 0;
    var accepted = 0;
    var acquired = false;
    try {
      final ready = draft == null
          ? outputPresetTargetError(target)
          : outputGeqDraftTargetError(target);
      if (ready != null) throw StateError(ready);
      final preset = draft != null
          ? null
          : id == null
              ? _outputClipboard
              : await _findOutputPreset(target, id);
      if (cancellation != _outputRecallCancellation) {
        throw StateError('Recall cancelled.');
      }
      final changed = draftIdentity() ??
          (draft == null
              ? outputPresetTargetError(target)
              : _outputTargetReadyError(target));
      if (changed != null) throw StateError(changed);
      if (draft == null &&
          (preset == null || !_outputCompatible(target, preset))) {
        throw StateError('Copy a compatible output processor first.');
      }
      final advertised = draft == null
          ? target.controls
              .where((c) => c.preset)
              // Older GEQ presets contain only bands. Preserve the current
              // master when recalling them; newly captured presets include it.
              .where(
                (c) => !(target.surface == 'output_geq' &&
                    c.id == 'geq_master_gain' &&
                    !preset!.values.containsKey(c.id)),
              )
              .toList()
          : outputGeqBands(target.controls);
      final values = <String, double>{};
      for (final entry in (draft ?? preset!.values).entries) {
        final value = entry.value;
        if (value is! num || !value.isFinite) {
          throw StateError('The proposal contains a non-numeric output value.');
        }
        values[entry.key] = value.toDouble();
      }
      final fields = <DestinationControlVm>[];
      for (final field in advertised) {
        final active = field.activeIn(target.controls, proposal: values);
        if (active == null) {
          throw StateError(
            'The proposal has an unknown or invalid dependency.',
          );
        }
        if (active) {
          fields.add(field);
        } else {
          // Old presets may store dormant state. Ignore only fields whose
          // own advertised dependency is explicitly inactive in this proposal.
          // Their actual values/revisions remain untouched in the block guard.
          values.remove(field.id);
        }
      }
      final dependencies =
          advertised.map((c) => c.dependencyId).whereType<String>().toSet();
      // One-level dependencies are validated by activeIn. Shapes must be
      // independently confirmed before activating/deactivating their fields.
      final ordered = [
        ...fields.where((c) => dependencies.contains(c.id)),
        ...fields.where((c) => !dependencies.contains(c.id)),
      ];
      // Restore gains first. A cancelled recall never activates a partially
      // populated graphic curve by switching modes early. Declared
      // dependencies still lead, as their fields depend on them.
      if (draft == null &&
          mode != null &&
          !dependencies.contains(mode.control.id) &&
          ordered.remove(mode.control)) {
        ordered.add(mode.control);
      }
      total = fields.length;
      if (values.length != total ||
          fields.any(
            (c) =>
                values[c.id] is! num ||
                !c.allowsValue((values[c.id] as num).toDouble()),
          )) {
        throw StateError(
          'The proposal does not match all advertised settings and domains on this output.',
        );
      }
      // The original block (including bypass states) is held through every
      // step. Only our just-written descriptor may advance; peer edits, ABA
      // revisions, reconnects and catalogue changes stop the next dispatch.
      final snapshot = List<DestinationControlVm>.of(target.controls);
      _outputRecall = target;
      acquired = true;
      notifyListeners();
      for (final field in ordered) {
        if (cancellation != _outputRecallCancellation) {
          throw StateError('Recall cancelled.');
        }
        final stale = draftIdentity() ?? _outputSnapshotError(target, snapshot);
        if (stale != null) throw StateError(stale);
        final index = snapshot.indexWhere((c) => c.id == field.id);
        final control = snapshot[index];
        if (control.activeIn(snapshot) != true) {
          throw StateError('Output dependency changed; recall stopped.');
        }
        final value = (values[field.id] as num).toDouble();
        if (control.value != value) {
          sent++;
          final guardedEq = mode != null;
          DestinationControlVm? receipt;
          final error = await _sendDestinationControl(
            control,
            value,
            guard: snapshot,
            onApplied: guardedEq ? (row) => receipt = row : null,
          );
          if (error != null) throw StateError(error);
          accepted++;
          final identity = draftIdentity() ?? _outputIdentityError(target);
          if (identity != null) throw StateError(identity);
          final live = engine.destinationControls
              .where(
                (c) => c.target == target.target && c.surface == target.surface,
              )
              .toList();
          final result = live.where((c) => c.id == control.id).firstOrNull;
          if (result == null ||
              (guardedEq && result != receipt) ||
              result.value != value ||
              !result.available ||
              result.authority != 'verified') {
            throw StateError(
              'Command accepted without matching output state; result uncertain.',
            );
          }
          // Do not replace domains or any sibling from a fresh snapshot.
          // Backend guards recheck this block under the provider write lock.
          if (!_sameOutputDomain(control, result)) {
            throw StateError(
              'Output descriptor changed while writing; result uncertain.',
            );
          }
          snapshot[index] = result;
          final stale =
              draftIdentity() ?? _outputSnapshotError(target, snapshot);
          if (stale != null) throw StateError(stale);
        }
        if (snapshot[index].authority == 'verified') confirmed++;
      }
      if (cancellation != _outputRecallCancellation) {
        throw StateError('Recall cancelled.');
      }
      final finalError =
          draftIdentity() ?? _outputSnapshotError(target, snapshot);
      if (finalError != null) throw StateError(finalError);
      return ProcessorPresetResult(
        error: confirmed == total
            ? null
            : '$accepted changes accepted; $confirmed of $total settings verified by mixer readback. Remaining values are unconfirmed.',
        confirmed: confirmed,
        total: total,
      );
    } catch (error) {
      return ProcessorPresetResult(
        error:
            '$error $sent writes attempted, $accepted accepted; $confirmed of $total settings verified. No changes were rolled back.',
        confirmed: confirmed,
        total: total,
      );
    } finally {
      if (acquired && identical(_outputRecall, target)) _outputRecall = null;
      if (!_presetDisposed) notifyListeners();
    }
  }

  bool _sameOutputDomain(DestinationControlVm a, DestinationControlVm b) {
    Map<String, dynamic> domain(DestinationControlVm control) =>
        control.descriptor
          ..remove('revision')
          ..remove('value')
          ..remove('authority');
    return a.epoch == b.epoch && jsonEncode(domain(a)) == jsonEncode(domain(b));
  }
}
