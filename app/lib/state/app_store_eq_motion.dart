part of 'app_store.dart';

abstract interface class _AppStoreEqMotionContract {
  _LinkedMotion? _linkedMotion(int ch, List<String> fields);
  Object? _linkedMotionValue(int ch, String field);

  /// The values of [rows] before this device changed them.
  Map<String, Map<String, Object>> _reviewedRows(
    Map<String, Map<String, Object>> rows,
  );
  void _queueLinkedEdit(
    int ch,
    String field,
    Object value,
    List<String> fields,
  );
  void _observeLinkedMotions(Map<String, dynamic> frame);
  bool _retryLinkedEdit(Map<String, dynamic> frame);
  void _pollLinkedMotions();
  void _releaseLinkedMotions();
  void _dropLinkedMotions();

  /// Forget what this device changed, on every strip or on settled ones.
  void _forgetReviewed({bool settled = false});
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

/// A touch of an EQ band whose values the mixer still has to confirm, for
/// example right after the page opened. It sends nothing itself. It starts the
/// guarded drag once that is possible, from the values that were touched.
class _EqWait implements EqGesture {
  _EqWait(
    this.store,
    this.ch,
    this.initial,
    this.ids,
    this.known, [
    this.earlier = const {},
  ]) : session = (store.connectionEpoch, store.controlAccessEpoch) {
    wanted.addAll(earlier);
  }

  /// How long a drag that ended still waits for the values.
  static const _lateMs = 2000;

  final _AppStoreEqMotion store;
  final int ch;
  final EqBandVm initial;
  final Map<String, String> ids;

  /// Which of f, g and q showed a value of the mixer when they were touched.
  /// The others showed a placeholder.
  final Set<String> known;

  /// What an earlier touch of the band let go and still waits for.
  final Map<String, double> earlier;
  final Object session;
  final wanted = <String, double>{};
  EqGesture? drag;
  double? releasedAt;

  bool get waiting => identical(store._eqWait, this);

  @override
  bool get active => drag?.active ?? waiting;

  void end([String? reason]) {
    if (!waiting) return;
    store._eqWait = null;
    if (reason != null) store._reportControlNotice(reason);
    if (wanted.isNotEmpty) store._showEq(ch, ids.values);
  }

  /// Something else is touched before the values came.
  void drop() => end(wanted.isEmpty ? null : 'EQ was not ready. Try again.');

  EqBandVm? start() {
    if (!waiting) return null;
    if (store._channel != ch ||
        session != (store.connectionEpoch, store.controlAccessEpoch)) {
      drop();
      return null;
    }
    final next = store._startEqGesture(initial, known);
    if (next == null) {
      return initial.copyWith(f: wanted['f'], g: wanted['g'], q: wanted['q']);
    }
    if (!next.active) {
      end(wanted.isEmpty ? null : 'EQ changed on the mixer.');
      return null;
    }
    drag = next;
    store._eqWait = null;
    return next.move(f: wanted['f'], g: wanted['g'], q: wanted['q']);
  }

  @override
  EqBandVm? move({double? f, double? g, double? q}) {
    if (drag == null && (!waiting || releasedAt != null)) return null;
    final shown = {'f': initial.f, 'g': initial.g, 'q': initial.q};
    for (final entry in {'f': f, 'g': g, 'q': q}.entries) {
      final value = entry.value;
      if (value == null || !value.isFinite) continue;
      // A placeholder that was not moved is no wish to set it.
      if (value == shown[entry.key] &&
          !known.contains(entry.key) &&
          !wanted.containsKey(entry.key)) {
        continue;
      }
      wanted[entry.key] = value;
    }
    if (drag case final drag?) {
      return drag.move(f: wanted['f'], g: wanted['g'], q: wanted['q']);
    }
    return start();
  }

  @override
  void finish({bool cancel = false}) {
    if (drag case final drag?) {
      if (cancel && earlier.isNotEmpty) {
        // Only this touch is taken back, not the one before it.
        drag.move(f: earlier['f'], g: earlier['g'], q: earlier['q']);
        return drag.finish();
      }
      return drag.finish(cancel: cancel);
    }
    if (!waiting || releasedAt != null) return;
    if (cancel) {
      if (earlier.isEmpty) return end();
      wanted
        ..clear()
        ..addAll(earlier);
    }
    if (wanted.isEmpty) return end();
    releasedAt = store._nowMs();
    store._showEq(ch, ids.values);
  }

  void poll() {
    if (wanted.isEmpty) return;
    start();
    final released = releasedAt;
    if (released == null) return;
    if (drag != null) {
      drag!.finish();
    } else if (store._nowMs() - released > _lateMs) {
      drop();
    }
  }
}

/// One touch of an EQ band. A later touch of the band takes over its motion.
class _EqDrag implements EqGesture {
  _EqDrag(this.motion, this.initial, this.ids);
  final _LinkedMotion motion;
  final EqBandVm initial;
  final Map<String, String> ids;

  bool get _holds => identical(motion.holder, this);

  @override
  bool get active => motion.active && _holds;

  @override
  EqBandVm? move({double? f, double? g, double? q}) {
    if (!active) return null;
    for (final entry in {'f': f, 'g': g, 'q': q}.entries) {
      final id = ids[entry.key]!;
      final value = entry.value;
      if (motion.grids[id] == null || value == null || !value.isFinite) {
        continue;
      }
      motion.want(id, value);
    }
    motion.dispatch();
    if (!active) return null;
    double? wanted(String prop) =>
        (motion.desired[ids[prop]] as num?)?.toDouble();
    return initial.copyWith(f: wanted('f'), g: wanted('g'), q: wanted('q'));
  }

  @override
  void finish({bool cancel = false}) {
    if (!_holds) return;
    motion.holder = null;
    if (cancel || motion.desired.isEmpty) {
      motion.stop();
      return;
    }
    // The last position may still have to wait for an earlier one.
    motion.dispatch();
    motion.store._showMotion(motion);
  }
}

/// The newest wanted value of each setting in one linked group.
///
/// One native write is in flight. The next one starts from the verified
/// readback of the last. The value where the finger let go is sent also when
/// an earlier write was slow or got lost. A value that somebody else set is
/// never a new starting point: it ends the motion.
class _LinkedMotion {
  _LinkedMotion(this.store, this.ch, this.fields, this.group, this.capture);

  /// How long the engine may take to answer one edit.
  static const _answerMs = 10000;

  /// How long after the last movement a failed edit is still tried again.
  static const _lateMs = ps.lateMoveMs;
  static const _tries = 7;
  static const _retryMs = 300;

  final _AppStoreEqMotion store;
  final int ch;
  final List<String> fields;

  /// Settings that one edit can move together.
  final Set<String> group;
  _LinkedEdit capture;

  /// The touch that moves these settings right now.
  Object? holder;
  final grids = <String, ParameterGrid?>{};
  final desired = <String, Object>{};

  /// What each setting could reach when this device first moved it.
  final scopes = <String, Object>{};

  /// Sent since the last verified readback. A late report may show them.
  final ours = <String, List<Object>>{};
  final arrived = <(String, String)>{};
  Map<String, Object>? sent;
  double sentAt = 0, movedAt = 0, retryAt = 0;
  int failures = 0;
  bool accepted = false, failed = false;

  bool get active => store._linkedMotions.contains(this);

  String get title => fields.first.startsWith('eq')
      ? 'EQ'
      : fields.first.startsWith('gate')
      ? 'Gate'
      : fields.first.startsWith('comp')
      ? 'Compressor'
      : 'Control';

  void stop([String? reason]) {
    if (!store._linkedMotions.remove(this)) return;
    if (reason == null) return;
    store._reportControlNotice(reason);
    store._showMotion(this);
  }

  void changed() => stop('$title changed on the mixer.');

  bool want(String id, Object value) {
    if (!scopes.containsKey(id)) {
      final edit = store._linkedEdit(ch, id, fields, settling: sent != null);
      if (edit == null) return false;
      scopes[id] = edit.scope;
    }
    final grid = grids[id];
    desired[id] = grid != null && value is num
        ? grid.snap(value.toDouble())
        : value;
    movedAt = store._nowMs();
    failures = 0;
    return true;
  }

  bool matches(String field, Object? actual, Object wanted) {
    if (actual is! num || wanted is! num) return actual == wanted;
    if (!actual.isFinite) return false;
    final grid = grids[field];
    if (grid != null) {
      return grid.includes(actual.toDouble()) &&
          grid.snap(actual.toDouble()) == wanted;
    }
    return (actual - wanted).abs() <= .0001 * math.max(1, wanted.abs());
  }

  bool isOurs(String field, Object? value) =>
      ours[field]?.any((wanted) => matches(field, value, wanted)) == true;

  void dispatch() {
    if (!active || sent != null || failed) return;
    final row = capture.rows['$ch'];
    final next = <String, Object>{
      for (final item in desired.entries)
        if (!matches(item.key, row?[item.key], item.value))
          item.key: item.value,
    };
    if (next.isEmpty) {
      if (holder == null) stop();
      return;
    }
    final primary = next.keys.first;
    final current = store._linkedEdit(ch, primary, fields);
    if (current == null) {
      // The mixer or its values are not there right now.
      wait();
      return;
    }
    if (current.scope != scopes[primary]) {
      stop('The channel changed. Open this again.');
      return;
    }
    for (final member in current.rows.entries) {
      final before = capture.rows[member.key];
      if (before == null) continue;
      for (final item in member.value.entries) {
        if (before.containsKey(item.key) &&
            before[item.key] != item.value &&
            !isOurs(item.key, item.value)) {
          changed();
          return;
        }
      }
    }
    capture = current;
    // A lost confirmation of an earlier write can show here.
    if (matches(primary, capture.rows['$ch']?[primary], next[primary]!)) {
      if (desired.entries.every(
        (item) => matches(item.key, capture.rows['$ch']?[item.key], item.value),
      )) {
        if (holder == null) stop();
        return;
      }
      dispatch();
      return;
    }
    final others = {
      if (group.contains(primary))
        for (final item in next.entries)
          if (item.key != primary && group.contains(item.key))
            item.key: item.value,
    };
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
    final edit = {primary: next[primary]!, ...others};
    sentAt = store._nowMs();
    sent = edit;
    accepted = false;
    arrived.clear();
    for (final item in edit.entries) {
      ours.putIfAbsent(item.key, () => []).add(item.value);
    }
    store._noteReviewed(capture.rows, edit);
    unawaited(
      store._command(store._clientId, command).catchError((Object error) {
        stop('$title is not available now.');
      }),
    );
  }

  void wait() {
    failed = true;
    retryAt = store._nowMs() + _retryMs;
  }

  /// The edit did not get through. Returns whether it is tried again.
  bool fail() {
    if (sent == null || failed) return true;
    failures++;
    if (failures >= _tries || store._nowMs() - movedAt > _lateMs) {
      stop('$title unconfirmed. Check the mixer.');
      return false;
    }
    failed = true;
    retryAt = store._nowMs() + _retryMs * failures;
    return true;
  }

  void observe(Map<String, dynamic> frame) {
    final kind = frame['type'];
    final member = frame['ch'];
    if (kind == 'error' &&
        (member == null || capture.rows.containsKey('$member'))) {
      if (frame['locked_by'] != null) {
        stop('$title unconfirmed. Check the mixer.');
      } else {
        fail();
      }
      return;
    }
    if (kind == 'locks' ||
        kind == 'caps' ||
        kind == 'link' ||
        kind == 'destination_controls' ||
        kind == 'destination_changes') {
      checkScope();
      return;
    }
    final before = capture.rows['$member'];
    if (before == null) return;
    if (kind == 'param_invalidated' ||
        kind == 'param' && frame['field'] == 'link') {
      checkScope();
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
        if (isOurs(id, value)) continue;
        if (value != before[id] || arrived.contains(observed)) {
          changed();
          return;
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
          id == sent!.keys.first &&
          frame['authority'] == 'verified') {
        accepted = true;
      }
    }
  }

  /// Values that are missing for a moment do not end the motion. Another
  /// target does.
  void checkScope() {
    final id = sent?.keys.first ?? scopes.keys.firstOrNull;
    if (id == null) return;
    final current = store._linkedEdit(ch, id, fields, settling: true);
    if (current != null && current.scope != scopes[id]) {
      stop('The channel changed. Open this again.');
    }
  }

  void settle() {
    if (!active) return;
    final now = store._nowMs();
    final pending = sent;
    if (accepted && pending != null) {
      final current = store._linkedEdit(
        ch,
        pending.keys.first,
        fields,
        settling: true,
      );
      if (current != null) {
        if (current.scope != capture.scope ||
            !setEquals(current.rows.keys.toSet(), capture.rows.keys.toSet())) {
          stop('The channel changed. Open this again.');
          return;
        }
        var complete = true;
        for (final row in current.rows.entries) {
          final old = capture.rows[row.key]!;
          for (final id in old.keys) {
            final value = row.value[id];
            final wanted = pending[id];
            if (wanted != null && matches(id, value, wanted)) continue;
            if (old[id] != value && !isOurs(id, value)) {
              changed();
              return;
            }
            // Linked echoes can straddle adjacent polls.
            if (wanted != null) complete = false;
          }
        }
        if (complete) {
          capture = current;
          sent = null;
          accepted = failed = false;
          failures = 0;
          arrived.clear();
          ours.clear();
          dispatch();
          return;
        }
      }
    }
    if (failed) {
      if (now < retryAt) return;
      if (holder == null && now - movedAt > _lateMs) {
        stop('$title unconfirmed. Check the mixer.');
        return;
      }
      failed = accepted = false;
      sent = null;
      arrived.clear();
      dispatch();
      return;
    }
    if (pending != null && now - sentAt >= _answerMs) {
      stop('$title unconfirmed. Check the mixer.');
    }
  }
}

mixin _AppStoreEqMotion on _AppStoreContext {
  final _linkedMotions = <_LinkedMotion>[];
  _EqWait? _eqWait;

  /// Per strip and setting: the value before this device moved it, and the
  /// values that it had since then.
  final _reviewed = <(String, String), (Object, List<Object>)>{};

  @override
  _LinkedMotion? _linkedMotion(int ch, List<String> fields) => _linkedMotions
      .where((motion) => motion.ch == ch && listEquals(motion.fields, fields))
      .firstOrNull;

  /// The control stays where the finger moved it.
  @override
  Object? _linkedMotionValue(int ch, String field) {
    for (final motion in _linkedMotions) {
      if (motion.ch != ch) continue;
      final value = motion.desired[field];
      if (value != null) return value;
    }
    final wait = _eqWait;
    if (wait != null && wait.ch == ch) {
      for (final id in wait.ids.entries) {
        if (id.value == field) return wait.wanted[id.key];
      }
    }
    return null;
  }

  static bool _sameValue(Object a, Object b) =>
      a == b ||
      a is num && b is num && (a - b).abs() <= .000002 * math.max(1, b.abs());

  void _noteReviewed(
    Map<String, Map<String, Object>> rows,
    Map<String, Object> edit,
  ) {
    for (final row in rows.entries) {
      for (final item in edit.entries) {
        final value = row.value[item.key];
        if (value == null) continue;
        final key = (row.key, item.key);
        final known = _reviewed[key];
        final origin =
            known != null && known.$2.any((old) => _sameValue(value, old))
            ? known.$1
            : value;
        _reviewed[key] = (origin, [value, item.value]);
      }
    }
  }

  @override
  Map<String, Map<String, Object>> _reviewedRows(
    Map<String, Map<String, Object>> rows,
  ) {
    if (_reviewed.isEmpty) return rows;
    var replaced = false;
    Object before(String member, String field, Object value) {
      final known = _reviewed[(member, field)];
      if (known == null || !known.$2.any((own) => _sameValue(value, own))) {
        return value;
      }
      replaced = true;
      return known.$1;
    }

    final result = {
      for (final row in rows.entries)
        row.key: {
          for (final item in row.value.entries)
            item.key: before(row.key, item.key, item.value),
        },
    };
    return replaced ? result : rows;
  }

  /// Redraw the control after its shown value changed.
  void _showMotion(_LinkedMotion motion) =>
      _showEq(motion.ch, motion.desired.keys);

  void _showEq(int ch, Iterable<String> fields) {
    _invalidateDerived();
    var rest = fields.isEmpty;
    for (final id in fields) {
      if (_AppStorePoll._eqHotField.hasMatch(id)) {
        _noteEq(ch, id);
      } else {
        rest = true;
      }
    }
    if (rest) notifyListeners();
  }

  @override
  void _queueLinkedEdit(
    int ch,
    String field,
    Object value,
    List<String> fields,
  ) {
    var motion = _linkedMotion(ch, fields);
    if (motion == null) {
      final capture = _linkedEdit(ch, field, fields);
      if (capture == null || capture.observed == value) return;
      motion = _LinkedMotion(this, ch, fields, <String>{}, capture);
      _linkedMotions.add(motion);
    }
    motion.grids.putIfAbsent(
      field,
      () => ParameterGrid.fromMetadata(paramMetadata(field)),
    );
    if (!motion.want(field, value)) {
      if (motion.desired.isEmpty) motion.stop();
      return;
    }
    motion.dispatch();
    _showMotion(motion);
  }

  @override
  EqGesture? beginEqGesture(EqBandVm band) {
    final earlier = _eqWait;
    if (earlier != null &&
        earlier.ch == _channel &&
        earlier.initial.band == band.band) {
      // The same band again. What it shows is not on the mixer yet.
      return _eqWait = _EqWait(
        this,
        _channel,
        earlier.initial,
        earlier.ids,
        earlier.known,
        Map.of(earlier.wanted),
      );
    }
    earlier?.drop();
    final gesture = _startEqGesture(band);
    if (gesture != null) return gesture;
    final ids = _eqIds(band);
    if (_linkedEditFields(ids['f']!) == null) return null;
    final holder = engine.locks[_channel];
    if (!engine.connected ||
        !engine.capsReady ||
        engine.syncEpoch == null ||
        holder != null && holder != engine.clientId ||
        !accessTargetAllowed(stripKey) ||
        !ids.values.any((id) => _accessParamAllowed(_channel, id))) {
      return const _BlockedEqGesture();
    }
    return _eqWait = _EqWait(this, _channel, band, ids, {
      for (final (prop, leaf) in const [
        ('f', 'freq'),
        ('g', 'gain'),
        ('q', 'q'),
      ])
        if (paramNum('eq${band.band}_$leaf') != null) prop,
    });
  }

  Map<String, String> _eqIds(EqBandVm band) => {
    for (final prop in ['f', 'g', 'q'])
      prop: _providerLeaf(engine, 'eq${band.band}_$prop'),
  };

  /// Null when the provider has no guarded edit for the band, or when its
  /// values are not all confirmed right now. Only the [known] values of the
  /// band were on screen, so only they have to be the ones of the mixer.
  EqGesture? _startEqGesture(
    EqBandVm band, [
    Set<String> known = const {'f', 'g', 'q'},
  ]) {
    final ids = _eqIds(band);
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
    if (group is! List ||
        group.length != ids.length ||
        !group.toSet().containsAll(ids.values) ||
        !fields.toSet().containsAll(ids.values) ||
        !supports(primary)) {
      return const _BlockedEqGesture();
    }
    var motion = _linkedMotion(_channel, fields);
    if (motion == null) {
      final capture = _linkedEdit(_channel, primary, fields);
      if (capture == null) return null;
      final visible = capture.rows['$_channel'];
      final shown = {'f': band.f, 'g': band.g, 'q': band.q};
      if (known.any((prop) => visible?[ids[prop]] != shown[prop])) {
        return const _BlockedEqGesture();
      }
      motion = _LinkedMotion(
        this,
        _channel,
        fields,
        ids.values.toSet(),
        capture,
      );
    }
    final grids = <String, ParameterGrid>{};
    for (final id in ids.values) {
      if (!supports(id)) continue;
      final grid = ParameterGrid.fromMetadata(paramMetadata(id));
      if (grid == null) return const _BlockedEqGesture();
      grids[id] = grid;
    }
    motion.grids.addAll(grids);
    motion.group.addAll(ids.values);
    if (!motion.active) _linkedMotions.add(motion);
    final row = motion.capture.rows['$_channel'];
    double? read(String prop) =>
        known.contains(prop) ? null : (row?[ids[prop]] as num?)?.toDouble();
    final drag = _EqDrag(
      motion,
      band.copyWith(f: read('f'), g: read('g'), q: read('q')),
      ids,
    );
    motion.holder = drag;
    return drag;
  }

  @override
  void _forgetReviewed({bool settled = false}) {
    if (_reviewed.isEmpty) return;
    if (!settled) return _reviewed.clear();
    final moving = {for (final motion in _linkedMotions) '${motion.ch}'};
    _reviewed.removeWhere((key, _) => !moving.contains(key.$1));
  }

  /// A value that this device did not set, or that somebody else reports,
  /// is a change that every open control has to see.
  void _reviewReport(Map<String, dynamic> frame) {
    final values = switch (frame['type']) {
      'param' => {frame['field']: frame['value']},
      'params' => frame['values'],
      _ => null,
    };
    if (values is! Map) return;
    final member = '${frame['ch']}';
    final by = frame['by'];
    final writer = engine.clientId.isEmpty ? _clientId : engine.clientId;
    final foreign = by != null && by != writer;
    _reviewed.removeWhere((key, known) {
      if (key.$1 != member || !values.containsKey(key.$2)) return false;
      final value = values[key.$2];
      return foreign ||
          value is! Object ||
          !known.$2.any((own) => _sameValue(value, own));
    });
  }

  @override
  void _observeLinkedMotions(Map<String, dynamic> frame) {
    if (_reviewed.isNotEmpty) _reviewReport(frame);
    for (final motion in _linkedMotions.toList()) {
      motion.observe(frame);
    }
  }

  /// Whether this failure needs no message, because the edit is sent again.
  @override
  bool _retryLinkedEdit(Map<String, dynamic> frame) {
    if (frame['locked_by'] != null || frame['ch'] == null) return false;
    var retried = false;
    for (final motion in _linkedMotions.toList()) {
      final sent = motion.sent;
      if (motion.ch != frame['ch'] || sent == null) continue;
      if (frame['type'] == 'edit_not_sent' &&
          sent.keys.first != frame['field']) {
        continue;
      }
      if (motion.fail()) retried = true;
    }
    return retried;
  }

  @override
  void _pollLinkedMotions() {
    _eqWait?.poll();
    for (final motion in _linkedMotions.toList()) {
      motion.settle();
    }
  }

  /// The mixer is gone. What it did not confirm is not tried again.
  @override
  void _dropLinkedMotions() {
    final shown = {
      for (final motion in _linkedMotions) (motion.ch, motion.desired.keys),
      if (_eqWait case final wait?) (wait.ch, wait.ids.values),
    };
    _eqWait = null;
    _linkedMotions.clear();
    for (final (ch, fields) in shown) {
      _showEq(ch, fields);
    }
  }

  /// Another strip opens. What was let go still reaches the mixer.
  @override
  void _releaseLinkedMotions() {
    _eqWait?.drop();
    for (final motion in _linkedMotions.toList()) {
      motion.holder = null;
      if (motion.desired.isEmpty) motion.stop();
    }
  }
}
