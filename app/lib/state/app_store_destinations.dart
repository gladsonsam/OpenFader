part of 'app_store.dart';

// Capability-addressed destination edits and result deadlines.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreDestinationsContract {
  void _interruptDestinationEdits(String error);
  bool _destinationHasPending(String target);
  double? _destinationAwaited(DestinationControlVm control);
  bool get _soloChangePending;
  bool _soloPendingFor(DestinationControlVm row);
  _DestinationEdit? _soloEditOf(DestinationControlVm row);
  Future<String?> _sendInTurn(
    DestinationControlVm control,
    double value, {
    bool wide = false,
    void Function(DestinationControlVm)? onApplied,
  });
  Future<String?> _sendDestinationControl(
    DestinationControlVm control,
    double value, {
    List<DestinationControlVm>? guard,
    void Function(DestinationControlVm)? onApplied,
  });
  void _pollDestinationEdits(double now);
  void _receiveDestinationResult(Map<String, dynamic> frame);
  bool _refuseDestination(String id, String message);
}

mixin _AppStoreDestinations on _AppStoreContext {
  int _destinationRequestSequence = 0;
  final Map<String, _DestinationEdit> _destinationEdits = {};

  /// The newest value a control still has to get, while an earlier change of
  /// its target is on its way.
  final Map<(String, String, String), _DestinationTurn> _destinationTurns = {};

  @override
  DestinationControlVm? keyListenFor(String target, {required bool gate}) =>
      engine.destinationControls.where((row) =>
          row.target == target &&
          row.id == (gate ? 'gate_key_listen' : 'comp_key_listen') &&
          row.keyListen &&
          _destinationOpen(row)).singleOrNull;

  /// Whether this device may ever change it.
  @override
  bool _destinationOpen(DestinationControlVm control) =>
      engine.clientPolicy?.waiting == true ||
      _accessDestinationAllowed(control, lasting: true);

  @override
  bool destinationControlIsCurrent(DestinationControlVm control) =>
      _accessDestinationAllowed(control) &&
      (control.surface == 'output_link'
          ? engine.outputRelationshipsValid &&
                _outputRelationship(control.target) != null
          : _destinationOutputFamily(control) == null ||
                _captureOutputEdit(
                      control.target,
                      _destinationOutputFamily(control)!,
                    )?.target ==
                    control.target) &&
      !_presetDisposed &&
      _online &&
      engine.connected &&
      engine.capsReady &&
      !locked &&
      control.available &&
      !control.readOnly &&
      control.activeIn(engine.destinationControls) == true &&
      ((control.surface != 'global' &&
              control.surface != 'fx' &&
              control.surface != 'fx_insert' &&
              control.surface != 'usb_interface' &&
              control.surface != 'safe_levels' &&
              control.surface != 'clock_rate' &&
              control.surface != 'midi_setup' &&
              control.surface != 'mute_behavior' &&
              control.surface != 'mute_group' &&
              !control.keyListen &&
              !control.exclusiveSolo &&
              !control.guardedSolo &&
              !control.targetSolo &&
              !control.talkbackGesture) ||
          control.authority == 'verified') &&
      !_outputPresetBusy(control.target) &&
      engine.destinationControls.contains(control);

  @override
  Future<String?> setDestinationControl(
    DestinationControlVm control,
    double value,
  ) {
    if (control.surface == 'key_listen' ||
        control.surface == 'exclusive_solo' ||
        control.guardedSolo ||
        control.surface == 'mute_group' ||
        !destinationControlIsCurrent(control)) {
      return Future.value(
        'Connection or setting changed. Reopen this control.',
      );
    }
    // Shared global configuration uses an exact provider block guard too.
    // It is never preset material; the guard prevents peer/ABA changes while
    // an editor is open and waits for independently verified readback.
    final guarded =
        control.surface == 'global' ||
        control.surface == 'fx' ||
        control.surface == 'fx_insert' ||
        control.surface == 'routing' ||
        control.surface == 'input_insert' ||
        (control.surface == 'send' && control.id == 'tap') ||
        control.surface == 'automix_settings' ||
        control.surface == 'bus_link' ||
        control.surface == 'output_link' ||
        control.surface == 'link_policy' ||
        control.surface == 'usb_interface' ||
        control.surface == 'safe_levels' ||
        control.surface == 'clock_rate' ||
        control.surface == 'midi_setup' ||
        control.surface == 'mute_behavior' ||
        control.surface.startsWith('output_') ||
        control.targetSolo ||
        control.talkbackGesture;
    return guarded
        ? _sendInTurn(control, value)
        : _sendDestinationControl(control, value);
  }

  /// The change that this one has to wait for. With [wide] any change of the
  /// same kind, because the mixer handles them as one bank.
  _DestinationEdit? _editBefore(DestinationControlVm control, bool wide) =>
      _destinationEdits.values
          .where(
            (edit) =>
                (wide || edit.target.target == control.target) &&
                edit.target.surface == control.surface,
          )
          .firstOrNull;

  /// A change is checked against everything its target shows. So a quick second
  /// one waits for the first and starts from what that one left. Of several
  /// values for one control only the newest is sent.
  @override
  Future<String?> _sendInTurn(
    DestinationControlVm control,
    double value, {
    bool wide = false,
    void Function(DestinationControlVm)? onApplied,
  }) async {
    const changed = 'Connection or setting changed. Reopen this control.';
    final key = (control.target, control.surface, control.id);
    final turn = _destinationTurns[key] = _DestinationTurn(value);
    var current = control;
    var before = _editBefore(control, wide);
    if (before != null) {
      final seen = {control.value};
      while (before != null) {
        final error = await before.done.future;
        if (_presetDisposed || !identical(_destinationTurns[key], turn)) {
          return null;
        }
        if (error == null && before.target.id == control.id) {
          seen.add(before.recalledValue);
        }
        before = _editBefore(control, wide);
      }
      final now = engine.destinationControls
          .where((row) => row.sameSetting(control))
          .singleOrNull;
      if (now == null ||
          !seen.contains(now.value) ||
          !listEquals(now.members, control.members) ||
          !destinationControlIsCurrent(now)) {
        _destinationTurns.remove(key);
        return changed;
      }
      current = now;
    }
    _destinationTurns.remove(key);
    return _sendDestinationControl(
      current,
      value,
      guard: engine.destinationControls
          .where(
            (row) =>
                row.target == control.target && row.surface == control.surface,
          )
          .toList(growable: false),
      onApplied: onApplied,
    );
  }

  /// What a control will have once the changes on their way are through.
  @override
  double? _destinationAwaited(DestinationControlVm control) =>
      _destinationTurns[(control.target, control.surface, control.id)]?.value ??
      _destinationEdits.values
          .where(
            (edit) =>
                edit.target.sameSetting(control) && edit.recalledValue != null,
          )
          .lastOrNull
          ?.recalledValue ??
      control.value;

  @override
  Future<DestinationEditResult> setDestinationControlWithReceipt(
      DestinationControlVm control, double value) async {
    if (!destinationControlIsCurrent(control) ||
        (!control.talkbackGesture && !control.keyListen && !control.exclusiveSolo) ||
        (control.exclusiveSolo && !_exclusiveSoloReady(control))) {
      return const DestinationEditResult(
          'Connection or access changed.');
    }
    DestinationControlVm? applied;
    final error = await _sendDestinationControl(
      control,
      value,
      guard: engine.destinationControls
          .where(
            (row) =>
                row.target == control.target && row.surface == control.surface,
          )
          .toList(growable: false),
      onApplied: (row) => applied = row,
    );
    return DestinationEditResult(
        error ??
            (applied == null
                ? 'Change unconfirmed. Check the mixer.'
                : null),
        applied);
  }

  @override
  bool _destinationHasPending(String target) => _destinationEdits.values.any(
    (edit) => _outputScopesOverlap(edit.target.target, target),
  );

  @override
  bool get _soloChangePending =>
      _destinationEdits.values.any(
          (edit) => edit.target.exclusiveSolo || edit.target.guardedSolo);

  /// Whether a solo on its way concerns the strips of [row]. Solos of other
  /// strips can follow each other.
  @override
  bool _soloPendingFor(DestinationControlVm row) =>
      _destinationEdits.values.any(
        (edit) =>
            edit.target.exclusiveSolo ||
            edit.target.guardedSolo &&
                (edit.target.surface == 'solo_clear' ||
                    row.surface == 'solo_clear' ||
                    edit.target.members.any(row.members.contains)),
      );

  /// The change of this very switch, or of the other side of its pair.
  @override
  _DestinationEdit? _soloEditOf(DestinationControlVm row) =>
      _destinationEdits.values
          .where(
            (edit) =>
                edit.recalledValue != null &&
                edit.target.surface == row.surface &&
                (edit.target.target == row.target ||
                    edit.target.guardedSolo &&
                        edit.target.members.length == 2 &&
                        edit.target.members.contains(row.target)),
          )
          .firstOrNull;

  @override
  Future<String?> _sendDestinationControl(
    DestinationControlVm control,
    double value, {
    List<DestinationControlVm>? guard,
    void Function(DestinationControlVm)? onApplied,
  }) {
    final family = _destinationOutputFamily(control);
    final relationship = family == null || family == 'link'
        ? null
        : _captureOutputEdit(control.target, family);
    if (family != null &&
        family != 'link' &&
        (relationship == null || relationship.target != control.target)) {
      return Future.value('Output relationship changed. Reopen this control.');
    }
    if (control.readOnly) {
      return Future.value('This mixer setting is read only.');
    }
    if (control.activeIn(engine.destinationControls) != true) {
      return Future.value(
        'This setting is inactive for the current configuration.',
      );
    }
    if (!_accessDestinationAllowed(control)) {
      return Future.value('This control is limited on this device.');
    }
    if (guard == null
        ? !destinationControlIsCurrent(control)
        : (!_online ||
              !engine.connected ||
              locked ||
              !engine.destinationControls.contains(control))) {
      return Future.value(
        'Connection or setting changed. Reopen this control.',
      );
    }
    final wireValue = control.wireValue(value);
    if (wireValue == null) {
      return Future.value('This setting is unavailable.');
    }
    if (wireValue == control.value) return Future.value(null);
    if (_destinationEdits.values.any(
      (edit) =>
          edit.target.target == control.target && edit.target.id == control.id,
    )) {
      return Future.value('A change to this destination is already pending.');
    }
    final id = 'destination-${engine.session}-${++_destinationRequestSequence}';
    final edit = _DestinationEdit(
      control,
      _nowMs() + 15000,
      recalledValue: guard == null ? null : wireValue,
      onApplied: onApplied,
    );
    _destinationEdits[id] = edit;
    unawaited(
      _command(
        _clientId,
        Cmds.destinationParam(
          id,
          control,
          wireValue,
          guard: guard,
          relationship: relationship?.relationship,
        ),
      ).then(
        (_) {},
        onError: (Object error) {
          if (guard != null) {
            _finishDestinationEdit(
              id,
              'Could not send output setting. ${plainError(error)} Its result is uncertain.',
            );
          }
          if (!_presetDisposed) _noteTransportError(error);
        },
      ),
    );
    return edit.done.future;
  }

  void _finishDestinationEdit(String id, String? error) {
    final edit = _destinationEdits.remove(id);
    if (edit != null && !edit.done.isCompleted) {
      if (error == null && edit.applied != null) {
        edit.onApplied?.call(edit.applied!);
      }
      edit.done.complete(error);
    }
  }

  @override
  void _interruptDestinationEdits(String error) {
    for (final id in _destinationEdits.keys.toList()) {
      _finishDestinationEdit(id, error);
    }
  }

  @override
  void _pollDestinationEdits(double now) {
    if (!_online || !engine.connected) {
      _interruptDestinationEdits(
        'Connection lost; the destination setting may have changed.',
      );
    }
    for (final entry in _destinationEdits.entries.toList()) {
      final edit = entry.value;
      // An external release exists only while the switch is on. Match its
      // verified receipt against the persistent switch after the change.
      if (edit.target.surface == 'solo_release' && edit.accepted) {
        final receipt = edit.applied;
        final current = engine.destinationControls.where((row) =>
            row.surface == 'manual_solo' && row.guardedSolo &&
            row.epoch == edit.target.epoch &&
            row.target == edit.target.target &&
            row.generation == edit.target.generation &&
            row.authority == 'verified').singleOrNull;
        if (receipt != null && current != null && now < edit.deadline) {
          if (current.revision == receipt.revision &&
              listEquals(current.members, receipt.members) &&
              current.value == 0) {
            _finishDestinationEdit(entry.key, null);
            continue;
          }
          if (current.revision! > receipt.revision!) {
            _finishDestinationEdit(entry.key, 'Solo changed elsewhere.');
            continue;
          }
        }
      }
      if (edit.onApplied != null &&
          edit.accepted &&
          edit.applied != null &&
          engine.destinationControls.any((row) =>
              row.epoch == edit.target.epoch &&
              row.target == edit.target.target &&
              row.id == edit.target.id &&
              row.generation == edit.applied!.generation &&
              row.authority == 'verified' &&
              row.revision != null &&
              row.revision! > edit.applied!.revision!)) {
        _finishDestinationEdit(entry.key,
            'Setting changed elsewhere. Check the mixer.');
        continue;
      }
      if (now < edit.deadline &&
          edit.accepted &&
          edit.recalledValue != null &&
          engine.destinationControls.any(
            (control) =>
                control.epoch == edit.target.epoch &&
                control.target == edit.target.target &&
                control.id == edit.target.id &&
                control.revision != edit.target.revision &&
                control.value == edit.recalledValue &&
                control.authority == 'verified' &&
                (edit.onApplied == null || control == edit.applied),
          )) {
        _finishDestinationEdit(entry.key, null);
        continue;
      }
      if (now >= entry.value.deadline) {
        _finishDestinationEdit(
          entry.key,
          'Command result or verified state did not arrive. The destination setting may have changed.',
        );
      }
    }
  }

  @override
  bool _refuseDestination(String id, String message) {
    if (!_destinationEdits.containsKey(id)) return false;
    _finishDestinationEdit(id, message);
    return true;
  }

  @override
  void _receiveDestinationResult(Map<String, dynamic> frame) {
    _pollDestinationEdits(_nowMs());
    final id = frame['request_id'];
    final edit = _destinationEdits[id];
    if (id is! String || edit == null || frame['epoch'] != edit.target.epoch) {
      return;
    }
    final rawApplied = frame['applied'];
    if (rawApplied is Map) {
      final row = DestinationControlVm.fromJson(edit.target.epoch, rawApplied);
      if (row != null &&
          row.target == edit.target.target &&
          row.surface == edit.target.surface &&
          row.id == edit.target.id &&
          row.generation == edit.target.generation &&
          row.revision != null &&
          row.revision != edit.target.revision &&
          row.talkbackGesture == edit.target.talkbackGesture &&
          row.exclusiveSolo == edit.target.exclusiveSolo &&
          row.guardedMuteGroup == edit.target.guardedMuteGroup &&
          (!row.guardedMuteGroup || listEquals(row.members, edit.target.members)) &&
          row.guardedSolo == edit.target.guardedSolo &&
          (!row.guardedSolo || listEquals(row.members, edit.target.members)) &&
          row.authority == 'verified' &&
          row.value == edit.recalledValue) {
        edit.applied = row;
      }
    }
    final message = frame['message'];
    if (frame['accepted'] == true &&
        message is! String &&
        edit.recalledValue != null) {
      // The engine unicasts its result BEFORE broadcasting destination state.
      // Hold guarded recalls until the shell poll has consumed both frames.
      edit.accepted = true;
      _pollDestinationEdits(_nowMs());
      return;
    }
    _finishDestinationEdit(
      id,
      message is String
          ? plainMessage(message)
          : frame['accepted'] == true
          ? null
          : 'The mixer rejected this change.',
    );
  }
}

class _DestinationTurn {
  _DestinationTurn(this.value);
  final double value;
}

class _DestinationEdit {
  _DestinationEdit(
    this.target,
    this.deadline, {
    this.recalledValue,
    this.onApplied,
  });
  final void Function(DestinationControlVm)? onApplied;
  DestinationControlVm? applied;
  final DestinationControlVm target;
  final double deadline;
  final double? recalledValue;
  bool accepted = false;
  final done = Completer<String?>();
}
