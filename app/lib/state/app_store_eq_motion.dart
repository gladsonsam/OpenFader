part of 'app_store.dart';

abstract interface class _AppStoreEqMotionContract {
  void _observeEqGesture(Map<String, dynamic> frame);
  void _pollEqGesture();
  void _cancelEqGesture();
}

class _BlockedEqGesture implements EqGesture {
  const _BlockedEqGesture();
  @override
  bool get active => false;
  @override
  EqBandVm? move({double? f, double? g, double? q}) => null;
  @override
  void finish({bool cancel = false}) {}
}

/// One native write in flight. Replace the next position as the finger
/// moves, and advance the capture only after verified readback on every
/// participant. A foreign value is never a new starting point for a drag.
class _EqMotion implements EqGesture {
  final _AppStoreEqMotion store;
  final int ch;
  final String key;
  final EqBandVm initial;
  final List<String> fields;
  final Map<String, String> ids;
  final Map<String, ParameterGrid> grids;
  final Object output;
  _LinkedEdit capture;
  final desired = <String, double>{};
  Map<String, double>? sent;
  double sentAt = 0, lastMovement = 0;
  bool accepted = false, finished = false;
  final arrived = <(String, String)>{};

  _EqMotion(
    this.store,
    this.ch,
    this.key,
    this.initial,
    this.fields,
    this.ids,
    this.grids,
    this.capture,
    this.output,
  );

  @override
  bool get active => identical(store._eqMotion, this);

  void stop([String? reason]) {
    if (!active) return;
    store._eqMotion = null;
    if (reason != null) store._reportControlNotice(reason);
  }

  @override
  void finish({bool cancel = false}) {
    finished = true;
    if (cancel || sent == null) stop();
  }

  @override
  EqBandVm? move({double? f, double? g, double? q}) {
    if (!active || finished) return null;
    for (final entry in {'f': f, 'g': g, 'q': q}.entries) {
      final id = ids[entry.key]!;
      final grid = grids[id];
      final value = entry.value;
      if (grid == null || value == null || !value.isFinite) continue;
      desired[id] = grid.snap(value);
    }
    lastMovement = store._nowMs();
    if (sent == null) dispatch();
    if (!active) return null;
    return initial.copyWith(
      f: desired[ids['f']],
      g: desired[ids['g']],
      q: desired[ids['q']],
    );
  }

  bool matches(String field, Object? actual, double wanted) {
    final grid = grids[field];
    return actual is num &&
        actual.isFinite &&
        grid != null &&
        grid.includes(actual.toDouble()) &&
        grid.snap(actual.toDouble()) == wanted;
  }

  _LinkedEdit? read() {
    if (store._channel != ch ||
        store.stripKey != key ||
        output != store._eqOutputIdentity) {
      return null;
    }
    return store._linkedEdit(ch, ids['f']!, fields, settling: sent != null);
  }

  void dispatch() {
    final current = read();
    if (current == null ||
        current.identity != capture.identity ||
        desired.keys.any((id) => !store.supports(id))) {
      stop('EQ changed. Reopen the band.');
      return;
    }
    final next = <String, double>{
      for (final item in desired.entries)
        if (!matches(item.key, capture.rows['$ch']?[item.key], item.value))
          item.key: item.value,
    };
    if (next.isEmpty) {
      if (finished) stop();
      return;
    }
    final primary = next.keys.first;
    final others = Map.of(next)..remove(primary);
    if (others.isNotEmpty &&
        capture.rows.values.any(
          (row) => !mapEquals(row, capture.rows['$ch']),
        )) {
      stop('Linked EQ bands differ.');
      return;
    }
    final command = Cmds.paramGuarded(ch, primary, next[primary]!, {
      ...capture.expected,
      if (others.isNotEmpty) 'coedit': jsonEncode(others),
    });
    sentAt = store._nowMs();
    sent = next;
    accepted = false;
    arrived.clear();
    unawaited(
      store._command(store._clientId, command).catchError((Object error) {
        stop('EQ unavailable. Check connection and access.');
      }),
    );
  }

  void observe(Map<String, dynamic> frame) {
    final kind = frame['type'];
    final member = frame['ch'];
    if (kind == 'error' &&
        (member == null || capture.rows.containsKey('$member'))) {
      stop('EQ unconfirmed. Check the mixer.');
      return;
    }
    if (kind == 'locks' ||
        kind == 'caps' ||
        kind == 'link' ||
        kind == 'destination_controls') {
      if (read()?.scope != capture.scope) stop('EQ target changed.');
    }
    final before = capture.rows['$member'];
    if (before == null) return;
    if (kind == 'param_invalidated' ||
        kind == 'param' && frame['field'] == 'link') {
      if (read()?.scope != capture.scope) stop('EQ target changed.');
      return;
    }
    final changes = kind == 'param'
        ? {frame['field']: frame['value']}
        : kind == 'params'
        ? frame['values']
        : null;
    if (changes is! Map) return;
    for (final id in before.keys) {
      if (!changes.containsKey(id)) continue;
      final value = changes[id];
      final wanted = sent?[id];
      final observed = ('$member', id);
      if (wanted == null || !matches(id, value, wanted)) {
        if (value != before[id] || arrived.contains(observed)) {
          stop('EQ changed on the mixer.');
        }
        continue;
      }
      arrived.add(observed);
      final writer = store.engine.clientId.isEmpty
          ? store._clientId
          : store.engine.clientId;
      if (kind == 'param' &&
          member == ch &&
          frame['by'] == writer &&
          frame['key'] == key &&
          id == sent!.keys.first &&
          frame['authority'] == 'verified') {
        accepted = true;
      }
    }
  }

  void settle() {
    final pending = sent;
    if (pending == null) return;
    final now = store._nowMs();
    if (now - sentAt >= ps.confirmTimeoutMs) {
      stop('EQ unconfirmed. Check the mixer.');
      return;
    }
    if (!accepted) return;
    final current = read();
    // Linked echoes can straddle adjacent polls.
    if (current == null) return;
    if (current.scope != capture.scope ||
        !setEquals(current.rows.keys.toSet(), capture.rows.keys.toSet())) {
      stop('EQ target changed.');
      return;
    }
    for (final row in current.rows.entries) {
      final old = capture.rows[row.key]!;
      for (final id in old.keys) {
        final value = row.value[id];
        final wanted = pending[id];
        if (wanted != null && matches(id, value, wanted)) continue;
        if (old[id] != value) {
          stop('EQ changed on the mixer.');
          return;
        }
        if (wanted != null) return;
      }
    }
    capture = current;
    sent = null;
    arrived.clear();
    // Never play a delayed movement after a long transport stall.
    if (now - lastMovement > 320 &&
        desired.entries.any(
          (entry) =>
              !matches(entry.key, capture.rows['$ch']?[entry.key], entry.value),
        )) {
      stop('EQ response delayed. Check the current band.');
      return;
    }
    dispatch();
  }
}

mixin _AppStoreEqMotion on _AppStoreContext {
  _EqMotion? _eqMotion;
  Object get _eqOutputIdentity => (
    _outputContextRevision,
    outputProcessingTarget,
    outputEqSelector?.control,
  );

  @override
  EqGesture? beginEqGesture(EqBandVm band) {
    _cancelEqGesture();
    final ids = {
      for (final prop in ['f', 'g', 'q'])
        prop: _providerLeaf(engine, 'eq${band.band}_$prop'),
    };
    final primary = ids['f']!;
    final fields = _linkedEditFields(primary);
    if (fields == null) return null;
    final rows = engine.parameterMetadata[primary]?['presentations'];
    final group = rows is List
        ? (rows
              .whereType<Map>()
              .where((row) => row.containsKey('linked_group'))
              .singleOrNull?['linked_group'])
        : null;
    final capture = _linkedEdit(_channel, primary, fields);
    if (capture == null ||
        group is! List ||
        group.length != ids.length ||
        !group.toSet().containsAll(ids.values) ||
        !fields.toSet().containsAll(ids.values) ||
        !supports(primary)) {
      return const _BlockedEqGesture();
    }
    final visible = capture.rows['$_channel'];
    if (visible?[ids['f']] != band.f ||
        visible?[ids['g']] != band.g ||
        visible?[ids['q']] != band.q) {
      return const _BlockedEqGesture();
    }
    final grids = <String, ParameterGrid>{};
    for (final id in ids.values) {
      if (!supports(id)) continue;
      final grid = ParameterGrid.fromMetadata(paramMetadata(id));
      if (grid == null) return const _BlockedEqGesture();
      grids[id] = grid;
    }
    return _eqMotion = _EqMotion(
      this,
      _channel,
      stripKey,
      band,
      fields,
      ids,
      grids,
      capture,
      _eqOutputIdentity,
    );
  }

  @override
  void _observeEqGesture(Map<String, dynamic> frame) =>
      _eqMotion?.observe(frame);
  @override
  void _pollEqGesture() => _eqMotion?.settle();
  @override
  void _cancelEqGesture() => _eqMotion = null;
}
