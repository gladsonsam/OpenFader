part of 'app_store.dart';

abstract interface class _AppStoreGainFadersContract implements GainFaderStore {
  bool get _gainFadersActive;
  void _observeGainFader(Map<String, dynamic> frame);
  void _pollGainFaders();
  void _interruptGainFaders({bool reset = false});
}

/// Capture the full source guard at touch down. Neither the focused channel
/// nor a later selection may supply any of these fields at release.
typedef _GainTarget = ({
  String key,
  _MixScope scope,
  Object head,
  Map<String, Object> expect,
  double db,
  ParameterStep step,
});

class _GainWrite {
  final _GainTarget target;
  final double desired, deadline;
  final double sentAt;
  bool delivered = false;

  /// No answer in time, so the cap shows the known gain again. The write can
  /// still be confirmed.
  bool late = false;
  bool verified = false;
  bool refreshing = false;
  bool sawDesired = false;
  _GainWrite(this.target, this.desired, this.sentAt)
      : deadline = sentAt + 10000;
}

mixin _AppStoreGainFaders
    on
        _AppStoreContext,
        _AppStoreMixCopy,
        _AppStoreStrips,
        _AppStoreChannel,
        _AppStoreInput {
  @override
  bool _gainFadersActive = false;
  final _gainNotes = <int, ValueNotifier<GainFaderState>>{};
  final _gainTouches = <int, _GainTarget>{};
  final _gainWrites = <int, _GainWrite>{};
  final _gainDirty = <int>{};
  final _gainUnconfirmed = <int>{};
  final _failedThisDrain = <int>{};

  @override
  Object? get gainFaderContext {
    final scope = _mixScope;
    return scope == null ? null : (scope, bank);
  }

  @override
  bool gainFaderApplies(int ch) => _stripParamApplies(ch, 'gain');

  @override
  bool get gainFadersOffered =>
      !engine.capsReady ||
      mixerProviderPolicy(engine.driver).preampStateLeaf != null &&
          engine.strips.any((s) =>
              _stripParamApplies(s.ch, 'gain') &&
              accessTargetAllowed(s.key) &&
              _accessParamAllowed(s.ch, 'gain'));

  @override
  bool get gainFadersAvailable {
    if (gainFaderContext == null ||
        !engine.capsReady ||
        mixerProviderPolicy(engine.driver).preampStateLeaf == null) {
      return false;
    }
    return engine.strips.any((s) {
      if (!accessTargetAllowed(s.key) || !_accessParamAllowed(s.ch, 'gain')) {
        return false;
      }
      if (!_stripParamApplies(s.ch, 'gain') || _gainStep(s.ch) == null) {
        return false;
      }
      final state = _readPreamp(s.ch)?.state;
      return state?['guard_value'] == true &&
          state?['gain_independent'] is bool;
    });
  }

  // Native detents live in the provider's ordered presentations.
  // Resolve any conditions against this strip, never the focused channel.
  @override
  Map<String, dynamic>? gainPresentationFor(int ch) {
    final meta = parameterPresentation(engine.parameterMetadata['gain'], (id) {
      if (!engine.valueKnown(ch, id) ||
          ps.isPending(_maps, ch, id) ||
          _presetVerifiedFields[ch]?.contains(id) != true) {
        return null;
      }
      final value = _maps.confirmed[ch]?[id];
      return value is num && value.isFinite ? value.toDouble() : null;
    });
    if (meta == null ||
        meta['kind'] != 'float' ||
        meta['available'] == false ||
        meta['hidden'] == true ||
        meta['read_only'] == true) {
      return null;
    }
    return meta;
  }

  ParameterStep? _gainStep(int ch) {
    final range = preampGainRangeFor(ch);
    if (range == null) return null;
    final meta = gainPresentationFor(ch);
    if (meta == null) return null;
    return parameterStep({...meta, 'min': range.first, 'max': range.last});
  }

  ({_GainTarget? target, String? reason}) _readGain(int ch) {
    final scope = _mixScope;
    final leaf = mixerProviderPolicy(engine.driver).preampStateLeaf;
    final key = engine.strips.where((s) => s.ch == ch).singleOrNull?.key;
    if (scope == null ||
        _transportError.isNotEmpty ||
        leaf == null ||
        key == null ||
        key.isEmpty ||
        !_stripParamApplies(ch, 'gain')) {
      return (target: null, reason: 'No gain');
    }
    if (engine.locks.containsKey(ch) ||
        !accessTargetAllowed(key) ||
        !_accessParamAllowed(ch, 'gain')) {
      return (target: null, reason: 'Locked');
    }
    final head = preampScopeFor(ch);
    if (head != null &&
        !head.gainIndependent &&
        (head.consumers.length > 1 ||
            head.linked ||
            head.gainMatch.isNotEmpty)) {
      return (target: null, reason: 'Shared');
    }
    if (_activePreampStateFor(ch)?['gain_available'] == false) {
      return (target: null, reason: 'No gain');
    }
    final step = _gainStep(ch);
    if (head == null || step == null) return (target: null, reason: 'No gain');
    final db = head.gain;
    final expect = _preampExpect(ch);
    if (db == null ||
        db < step.min ||
        db > step.max ||
        SendReceipt.number(db) == null ||
        SendReceipt.number(step.snap(db)) != SendReceipt.number(db) ||
        !head.editable ||
        !canEditControl(ch, 'gain') ||
        _presetEditingBlocked(ch, 'gain') ||
        expect['source'] != head.source ||
        expect[leaf] is! String ||
        expect.keys.any((field) => ps.isPending(_maps, ch, field))) {
      return (target: null, reason: 'Not ready');
    }
    if (!head.gainIndependent) return (target: null, reason: 'Shared');
    return (
      target: (
        key: key,
        scope: scope,
        head: (
          head.context,
          engine.parameterMetadata,
          engine.linkIp,
          engine.model,
        ),
        expect: Map<String, Object>.unmodifiable(expect),
        db: db,
        step: step,
      ),
      reason: null,
    );
  }

  GainFaderState _gainState(int ch) {
    final read = _readGain(ch);
    final write = _gainWrites[ch];
    final late = write?.late == true;
    return (
      db: read.target?.db ?? (late ? write!.target.db : null),
      step: read.target?.step,
      reason: _gainUnconfirmed.contains(ch)
          ? 'Unconfirmed'
          : late
          ? 'Not ready'
          : read.reason,
      pending: write != null && !late,
    );
  }

  @override
  ValueListenable<GainFaderState> gainFaderOf(int ch) =>
      _gainNotes.putIfAbsent(ch, () => ValueNotifier(_gainState(ch)));

  void _syncGain(int ch) {
    _gainNotes[ch]?.value = _gainState(ch);
  }

  @override
  void setGainFadersActive(bool active) {
    if (!active) cancelGainFaders();
    if (_gainFadersActive == active) return;
    _gainFadersActive = active;
    if (active) {
      for (final ch in _gainNotes.keys.toList()) {
        _syncGain(ch);
      }
    }
  }

  @override
  void cancelGainFaders() => _gainTouches.clear();

  @override
  GainFaderEdit? beginGainFader(int ch) {
    if (!_gainFadersActive ||
        !_monitorForeground ||
        _gainTouches.containsKey(ch) ||
        _gainWrites.containsKey(ch) ||
        _gainUnconfirmed.contains(ch)) {
      return null;
    }
    final target = _readGain(ch).target;
    if (target == null) return null;
    _gainTouches[ch] = target;
    // Record identity is unspecified. Capture the map allocated for this
    // gesture so a late cancel cannot release a newer touch on the same strip.
    bool retire() {
      if (!identical(_gainTouches[ch]?.expect, target.expect)) return false;
      _gainTouches.remove(ch);
      return true;
    }

    return (
      db: target.db,
      step: target.step,
      cancel: () {
        retire();
      },
      release: (value) {
        if (!retire() ||
            !_gainFadersActive ||
            !_monitorForeground ||
            !value.isFinite ||
            value < target.step.min ||
            value > target.step.max ||
            !_sameGainTouch(target, _readGain(ch).target)) {
          return false;
        }
        final db = target.step.snap(value);
        if (SendReceipt.number(db) == SendReceipt.number(target.db)) {
          return true;
        }
        final write = _GainWrite(target, db, _nowMs());
        _gainWrites[ch] = write;
        // Dispatch before notifying any listeners that could change context.
        unawaited(_dispatchGain(ch, write));
        _syncGain(ch);
        return true;
      },
    );
  }

  bool _sameGainSource(_GainTarget before, _GainTarget? current) =>
      current != null &&
      before.key == current.key &&
      before.head == current.head &&
      before.step == current.step &&
      before.scope.writer == current.scope.writer &&
      before.scope.client == current.scope.client &&
      before.scope.epoch == current.scope.epoch &&
      before.scope.session == current.scope.session &&
      before.scope.driver == current.scope.driver &&
      before.scope.access == current.scope.access &&
      mapEquals(before.expect, current.expect);

  bool _sameGainTouch(_GainTarget before, _GainTarget? current) =>
      _sameGainSource(before, current) &&
      before.scope == current!.scope &&
      before.db == current.db;

  Future<void> _dispatchGain(int ch, _GainWrite write) async {
    final target = write.target;
    try {
      final command = Cmds.paramGuarded(ch, 'gain', write.desired, {
        ...target.expect,
        'gain': target.db,
      });
      await _command(
        target.scope.client,
        Cmds.bindLiveEdit(command, target.scope.epoch),
      );
      write.delivered = true;
    } catch (_) {
      if (_gainWrites[ch] == write) {
        _failGain(ch);
        _syncGain(ch);
      }
    }
  }

  void _failGain(int ch) {
    if (_gainWrites.remove(ch) == null) return;
    _failedThisDrain.add(ch);
    _gainUnconfirmed.add(ch);
    _gainDirty.add(ch);
  }

  // Inspect each observation, including changes reversed within the same
  // batch. A cached 'params' update cannot acknowledge a guarded command.
  @override
  void _observeGainFader(Map<String, dynamic> frame) {
    if (_gainNotes.isEmpty &&
        _gainTouches.isEmpty &&
        _gainWrites.isEmpty &&
        _gainUnconfirmed.isEmpty) {
      return;
    }
    final type = frame['type'];
    final ch = frame['ch'];
    if (type == 'error') {
      for (final id in _gainWrites.keys.toList()) {
        if (ch == null || id == ch) _failGain(id);
      }
      return;
    }
    if (const {
      'locks',
      'state',
      'caps',
      'link',
      'you',
      'hello',
      'sync_epoch',
      'client_policy',
    }.contains(type)) {
      _gainDirty.addAll(_gainNotes.keys);
      for (final id in {..._gainTouches.keys, ..._gainWrites.keys}) {
        _checkGain(id);
      }
      return;
    }
    if (ch is! int ||
        (!_gainNotes.containsKey(ch) &&
            !_gainTouches.containsKey(ch) &&
            !_gainWrites.containsKey(ch) &&
            !_gainUnconfirmed.contains(ch))) {
      return;
    }
    bool affects(String field) => switch (type) {
      'param' => frame['field'] == field,
      'params' =>
        frame['values'] is Map && (frame['values'] as Map).containsKey(field),
      'param_invalidated' =>
        frame['fields'] is List && (frame['fields'] as List).contains(field),
      _ => false,
    };
    final leaf = mixerProviderPolicy(engine.driver).preampStateLeaf;
    if (![
      'gain',
      'link',
      'phantom',
      'source',
      'source_a',
      'source_b',
      'source_select',
      'usbreturn',
      ?leaf,
    ].any(affects)) {
      return;
    }
    _gainDirty.add(ch);
    final write = _gainWrites[ch];
    if (write != null && type == 'param_invalidated') {
      // A physical preamp update can expire the values for every consumer
      // before its own verified receipt arrives. A route loss is different.
      final fields = frame['fields'] as List;
      if (leaf == null ||
          !fields.every(
            (field) => field == 'gain' || field == 'phantom' || field == leaf,
          )) {
        _failGain(ch);
      } else if (affects('gain') || affects(leaf)) {
        write.refreshing = true;
      }
    }
    if (affects('gain')) {
      if (write == null) {
        // Only independent mixer observations can establish a new baseline.
        if (_gainUnconfirmed.contains(ch) &&
            !_failedThisDrain.contains(ch) &&
            type == 'params' &&
            frame['key'] ==
                engine.strips.where((s) => s.ch == ch).singleOrNull?.key &&
            _presetVerifiedFields[ch]?.contains('gain') == true) {
          _gainUnconfirmed.remove(ch);
        }
      } else if (type == 'param' && frame['by'] == write.target.scope.writer) {
        if (frame['authority'] != 'verified' ||
            frame['key'] != write.target.key ||
            SendReceipt.number(frame['value']) !=
                SendReceipt.number(write.desired)) {
          _failGain(ch);
        } else {
          write.verified = true;
        }
      }
    }
    _checkGain(ch);
  }

  void _checkGain(int ch) {
    final touch = _gainTouches[ch];
    final write = _gainWrites[ch];
    if (touch == null && write == null) return;
    final current = _readGain(ch).target;
    if (touch != null && !_sameGainTouch(touch, current)) {
      _gainTouches.remove(ch);
    }
    if (write == null) return;
    final before = write.target;
    final value = _maps.confirmed[ch]?['gain'];
    if (value != null) {
      if (SendReceipt.number(value) == SendReceipt.number(write.desired)) {
        write.sawDesired = true;
      } else if (write.verified || write.sawDesired || value != before.db) {
        _failGain(ch);
        return;
      }
    }
    if (current == null && write.refreshing && _samePartialGain(ch, before)) {
      return;
    }
    if (!_sameGainSource(before, current)) {
      _failGain(ch);
    } else {
      write.refreshing = false;
    }
  }

  // Never reissue the write. Wait only for missing gain/descriptor readings,
  // and check the entire original target again once they have both returned.
  bool _samePartialGain(int ch, _GainTarget before) {
    final leaf = mixerProviderPolicy(engine.driver).preampStateLeaf;
    if (leaf == null ||
        _mixScope != before.scope ||
        _transportError.isNotEmpty ||
        engine.locks.containsKey(ch) ||
        !accessTargetAllowed(before.key) ||
        !_accessParamAllowed(ch, 'gain') ||
        !engine.strips.any((s) => s.ch == ch && s.key == before.key) ||
        (engine.valueKnown(ch, 'gain') && engine.valueKnown(ch, leaf))) {
      return false;
    }
    final expected = _preampExpect(ch);
    return before.expect.entries.every(
      (e) =>
          !ps.isPending(_maps, ch, e.key) &&
          ((e.key == leaf && !engine.valueKnown(ch, leaf)) ||
              expected[e.key] == e.value),
    );
  }

  @override
  void _pollGainFaders() {
    if (_gainWrites.isNotEmpty) {
      final now = _nowMs();
      for (final ch in _gainWrites.keys.toList()) {
        final write = _gainWrites[ch]!;
        if (now >= write.deadline) {
          _failGain(ch);
        } else if (write.delivered && write.verified) {
          _checkGain(ch);
          if (write.refreshing) continue;
          if (!write.sawDesired) _failGain(ch);
          _gainWrites.remove(ch);
          _gainDirty.add(ch);
        } else if (!write.late && now >= write.sentAt + ps.confirmTimeoutMs) {
          write.late = true;
          _gainDirty.add(ch);
        }
      }
    }
    _failedThisDrain.clear();
    if (_gainDirty.isEmpty) return;
    final refresh = _gainDirty.toList();
    _gainDirty.clear();
    for (final ch in refresh) {
      _syncGain(ch);
    }
  }

  @override
  void _interruptGainFaders({bool reset = false}) {
    cancelGainFaders();
    if (reset) {
      _gainUnconfirmed.clear();
    } else {
      _gainUnconfirmed.addAll(_gainWrites.keys);
    }
    _gainWrites.clear();
    _gainDirty.addAll(_gainNotes.keys);
  }

  void _disposeGainFaders() {
    _interruptGainFaders(reset: true);
    for (final note in _gainNotes.values) {
      note.dispose();
    }
    _gainNotes.clear();
  }
}
