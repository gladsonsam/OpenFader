part of 'app_store.dart';

abstract interface class _AppStoreFxContract {
  bool fxTypeEditable(FxSlot slot);
  bool _fxCommandAllowed(Map command);
  void _receiveFxResult(Map<String, dynamic> frame);
  void _pollFxEdits();
  void _interruptFxEdits();
}

class _FxEdit {
  final FxParameter before;
  final FxPair? paired;
  final double value;
  final int session, access;
  final double deadline;
  final done = Completer<FxEditResult>();
  int? revision;

  _FxEdit(this.before, this.value, this.session, this.access, this.deadline,
      this.paired);

  int? get pairedRevision {
    final peer = paired?.other;
    if (peer == null) return null;
    return peer.revision + (fxWireValue(peer.value) == value ? 0 : 1);
  }
}

class _FxReplacement {
  final FxAlgorithm before;
  final String next;
  final int session, access;
  final double deadline;
  final done = Completer<String?>();
  int? revision;

  _FxReplacement(
    this.before,
    this.next,
    this.session,
    this.access,
    this.deadline,
  );
}

mixin _AppStoreFx on _AppStoreContext {
  final _fxEdits = <String, _FxEdit>{};
  final _fxReplacements = <String, _FxReplacement>{};
  int _fxSequence = 0;

  bool fxSlotEditable(FxSlot slot) =>
      !(slot.controlTarget != null && fxPresetBusy(slot.controlTarget!)) &&
      !_fxReplacements.values.any((r) => r.before.slot == slot.slot) &&
      _fxSlotAllowed(slot);

  bool _fxSlotAllowed(FxSlot slot) {
    final algorithm = slot.algorithm;
    if (algorithm == null ||
        algorithm.driver != engine.driver ||
        algorithm.epoch != engine.syncEpoch ||
        engine.clientPolicy?.allowRecall == false ||
        !engine.connected ||
        !_online ||
        _presetDisposed) {
      return false;
    }
    final mode = engine.destinationControls
        .where(
          (c) =>
              c.surface == 'fx' &&
              c.target == slot.controlTarget &&
              c.id == 'insert_mode',
        )
        .singleOrNull;
    return mode != null &&
        mode.targetName == slot.type &&
        mode.generation == algorithm.generation &&
        destinationControlIsCurrent(mode) &&
        !engine.strips.any(
          (strip) =>
              engine.locks.containsKey(strip.ch) &&
              engine.locks[strip.ch] != engine.clientId &&
              (mode.members.contains(strip.key) ||
                  _AppStoreAccess._targetKey(strip.key) == mode.target),
        );
  }

  FxSlot? _fxSlot(int slot) =>
      engine.fx.where((s) => s.slot == slot).singleOrNull;

  bool _completeFxSlot(FxSlot row) {
    final params = engine.fxTypes
        .where((t) => t['id'] == row.type)
        .singleOrNull?['params'];
    return row.guard is Map &&
        (row.guard as Map)['scope_revision'] is int &&
        params is List &&
        params.isNotEmpty &&
        params.length == row.params.length &&
        params.every(
          (p) =>
              p is Map &&
              p['id'] is String &&
              row.parameter(p['id'] as String) != null,
        );
  }

  @override
  bool fxTypeEditable(FxSlot slot) =>
      !engine.fxFixedTypes &&
      fxSlotEditable(slot) &&
      !_fxEdits.values.any((e) => e.before.algorithm.slot == slot.slot) &&
      _completeFxSlot(slot);

  Future<String?> replaceFxType(FxSlot slot, String next) {
    final before = slot.algorithm;
    if (before == null || !fxTypeEditable(slot) || slot.type == next) {
      return Future.value('FX slot changed. Reopen the picker.');
    }
    final id = 'fx-type-${engine.session}-${++_fxSequence}';
    final edit = _FxReplacement(
      before,
      next,
      engine.session,
      controlAccessEpoch,
      _nowMs() + 5000,
    );
    _fxReplacements[id] = edit;
    final command = Cmds.fxSetTypeGuarded(
      id,
      before,
      next,
      slot.guard!,
      slot.params,
    );
    unawaited(
      _command(
        _clientId,
        command,
      ).catchError((Object _) => _finishFxType(id, 'FX slot unavailable.')),
    );
    return edit.done.future;
  }

  void _finishFxType(String id, String? error) {
    _fxReplacements.remove(id)?.done.complete(error);
  }

  @override
  bool _fxCommandAllowed(Map command) {
    final slot = command['slot'];
    final id = command['id'];
    if (slot is! int) return false;
    final row = _fxSlot(slot);
    if (row == null) return false;
    if (command['cmd'] == 'fx_set_type_guarded') {
      final edit = _fxReplacements[command['request_id']];
      final expected = command['expected'];
      return edit != null &&
          expected is Map &&
          edit.before == row.algorithm &&
          edit.next == command['next'] &&
          row.type == command['algorithm'] &&
          _fxSlotAllowed(row) &&
          jsonEncode(row.guard) == jsonEncode(command['guard']) &&
          mapEquals(row.params, expected);
    }
    if (id is! String) return false;
    final before = row.parameter(id);
    final pending = _fxEdits[command['request_id']];
    if (pending == null ||
        pending.before != before ||
        pending.value != command['value'] ||
        pending.access != controlAccessEpoch ||
        pending.session != engine.session ||
        command['preset'] != null) {
      return false;
    }
    final pair = pending.paired;
    final guard = command['paired'];
    if (pair != null || guard != null) {
      if (pair == null ||
          guard is! Map ||
          row.pairFor(id) != pair ||
          !mapEquals(guard, fxPairGuard(pair))) {
        return false;
      }
    }
    return before != null &&
        fxSlotEditable(row) &&
        before.algorithm.driver == command['driver'] &&
        before.algorithm.epoch == command['epoch'] &&
        before.algorithm.generation == command['generation'] &&
        before.algorithm.name == command['algorithm'] &&
        before.algorithm.revision == command['revision'] &&
        before.revision == command['param_revision'] &&
        before.value == command['expected'];
  }

  Future<FxEditResult> writeFxParameter(FxParameter before, double value,
      {FxPair? paired}) => _writeFxParameter(before, value, paired: paired);

  Future<FxEditResult> _writeFxParameter(FxParameter before, double value,
      {FxPair? paired}) {
    final slot = _fxSlot(before.algorithm.slot);
    if (slot == null ||
        !fxSlotEditable(slot) ||
        slot.parameter(before.id) != before ||
        (paired != null && slot.pairFor(before.id) != paired) ||
        !value.isFinite ||
        value < 0 ||
        value > 1) {
      return Future.value((
        applied: null,
        paired: null,
        error: 'This was changed or locked on another device.',
      ));
    }
    final desired = fxWireValue(value);
    if (desired == fxWireValue(before.value)) {
      return Future.value((applied: before, paired: paired, error: null));
    }
    final id = 'fx-${engine.session}-${++_fxSequence}';
    final edit = _FxEdit(
      before,
      desired,
      engine.session,
      controlAccessEpoch,
      _nowMs() + ps.lateMoveMs,
      paired,
    );
    _fxEdits[id] = edit;
    unawaited(
      _command(_clientId, Cmds.fxParamGuarded(id, before, desired,
          paired: paired)).catchError(
        (Object _) => _finishFx(id, error: 'FX control unavailable.'),
      ),
    );
    return edit.done.future;
  }

  void _finishFx(String id, {FxParameter? applied, FxPair? paired, String? error}) {
    final edit = _fxEdits.remove(id);
    if (edit == null) return;
    edit.done.complete((applied: applied, paired: paired, error: error));
  }

  @override
  void _interruptFxEdits() {
    for (final id in _fxReplacements.keys.toList()) {
      _finishFxType(id, 'FX type unconfirmed. Check the mixer.');
    }
    for (final id in _fxEdits.keys.toList()) {
      _finishFx(id, error: 'FX change unconfirmed. Check the mixer.');
    }
  }

  static String? _fxMessage(Map<String, dynamic> frame) =>
      switch (frame['message']) {
        null => null,
        final message => plainMessage('$message'),
      };

  @override
  void _receiveFxResult(Map<String, dynamic> frame) {
    final id = frame['request_id'];
    if (id is! String) return;
    if (frame['type'] == 'fx_type_result') {
      final edit = _fxReplacements[id];
      if (edit == null) return;
      final revision = frame['revision'];
      if (frame['message'] != null ||
          frame['applied'] != edit.next ||
          revision is! int ||
          revision <= edit.before.revision) {
        _finishFxType(
          id,
          _fxMessage(frame) ?? 'FX type unconfirmed.',
        );
      } else {
        edit.revision = revision;
      }
      return;
    }
    final edit = _fxEdits[id];
    if (edit == null) return;
    final value = frame['applied'];
    final revision = frame['param_revision'];
    if (frame['message'] != null ||
        frame['stopped'] == true ||
        value is! num ||
        !value.isFinite ||
        fxWireValue(value.toDouble()) != edit.value ||
        revision is! int ||
        revision != edit.before.revision + 1 ||
        frame['paired_revision'] != edit.pairedRevision) {
      _finishFx(
        id,
        error: _fxMessage(frame) ?? 'FX change unconfirmed.',
      );
      return;
    }
    edit.revision = revision;
  }

  // Settle only after this poll has drained peer edits, locks and access changes.
  // A matching echo on its own is not a receipt for this client.
  @override
  void _pollFxEdits() {
    if (_fxEdits.isEmpty && _fxReplacements.isEmpty) return;
    final now = _nowMs();
    for (final id in _fxReplacements.keys.toList()) {
      final edit = _fxReplacements[id]!;
      final row = _fxSlot(edit.before.slot);
      final current = row?.algorithm;
      if (edit.session != engine.session ||
          edit.access != controlAccessEpoch ||
          !engine.connected ||
          row == null ||
          current == null ||
          current.driver != edit.before.driver ||
          current.epoch != edit.before.epoch ||
          current.generation != edit.before.generation ||
          now >= edit.deadline) {
        _finishFxType(id, 'FX type unconfirmed. Check the mixer.');
      } else if (edit.revision != null && current.revision >= edit.revision!) {
        if (current.revision != edit.revision || current.name != edit.next) {
          _finishFxType(id, 'FX type changed elsewhere.');
        } else if (_completeFxSlot(row)) {
          _finishFxType(id, null);
        }
      }
    }
    for (final id in _fxEdits.keys.toList()) {
      final edit = _fxEdits[id]!;
      final row = _fxSlot(edit.before.algorithm.slot);
      final current = row?.parameter(edit.before.id);
      final pair = edit.paired == null ? null : row?.pairFor(edit.before.id);
      if (edit.session != engine.session ||
          edit.access != controlAccessEpoch ||
          row == null ||
          !fxSlotEditable(row) ||
          current == null ||
          pair?.other.id != edit.paired?.other.id ||
          pair?.scopeRevision != edit.paired?.scopeRevision ||
          current.algorithm != edit.before.algorithm) {
        _finishFx(id, error: 'This was changed or locked on another device.');
      } else if (now >= edit.deadline) {
        _finishFx(id, error: 'FX change unconfirmed. Check the mixer.');
      } else if (edit.revision != null &&
          current.revision >= edit.revision! &&
          (pair == null || pair.other.revision >= edit.pairedRevision!)) {
        if (current.revision == edit.revision &&
            (pair == null ||
                (pair.other.revision == edit.pairedRevision &&
                    fxWireValue(pair.other.value) == edit.value)) &&
            fxWireValue(current.value) == edit.value) {
          _finishFx(id, applied: current, paired: pair);
        } else {
          _finishFx(id, error: 'FX value changed elsewhere.');
        }
      }
    }
  }
}
