part of 'app_store.dart';

abstract interface class _AppStorePreparedContract
    implements PreparedShowStore {
  void _pollPrepared(double now);
  void _receivePrepared(Map<String, dynamic> frame);
}

class _PreparedRequest {
  final String client;
  final double deadline;
  final done = Completer<Map<String, dynamic>>();
  _PreparedRequest(this.client, this.deadline);
}

const _preparedOdd = 'The answer about this show cannot be read.';

/// Shows made without a mixer. The engine keeps them and does the comparing
/// and writing. Here its answers become words.
mixin _AppStorePrepared on _AppStoreContext {
  final _pendingPrepared = <String, _PreparedRequest>{};
  int _preparedSequence = 0;
  bool _preparedClosed = false;

  @override
  bool get canPrepareMixer =>
      !engine.noMixer &&
      engine.connected &&
      engine.functions?.contains('prepared_shows') == true &&
      engine.clientPolicy?.allowsSharedChanges != false;

  @override
  String? get preparedHeld => engine.clientPolicy?.allowRecall == false
      ? 'The host does not allow this here'
      : blockedAccess.isNotEmpty
      ? 'Limited on this device'
      : null;

  @override
  Object get preparedSession => (
    _clientId,
    engine.driver,
    engine.syncEpoch,
    canPrepareMixer,
  );

  @override
  String get preparedDriver => engine.driver;

  @override
  Future<List<PreparedModel>> preparedModels() async =>
      _preparedRows(await _askPrepared({'op': 'models'}));

  @override
  Future<List<PreparedModel>> discardPrepared(PreparedModel show) async =>
      _preparedRows(
        await _askPrepared({
          'op': 'discard',
          'driver': show.driver,
          'model': show.model,
        }),
      );

  static List<PreparedModel> _preparedRows(Map<String, dynamic> result) => [
    for (final row in result['models'] as List)
      (
        driver: row['driver'] as String,
        model: row['model'] as String,
        label: row['label'] as String,
        edits: row['edits'] as int,
        taken: row['taken'] == true,
        open: row['open'] == true,
      ),
  ];

  @override
  Future<PreparedTaken> takeShow({bool replace = false}) async {
    final result = await _askPrepared({
      'op': 'take',
      'epoch': _preparedEpoch,
      'replace': replace,
    });
    return (
      taken: result['taken'] == true,
      label: result['label'] as String,
      edits: result['edits'] as int? ?? 0,
      values: result['values'] as int? ?? 0,
      missing: result['missing'] as int? ?? 0,
    );
  }

  @override
  Future<PreparedReview> comparePrepared(
    PreparedModel show, {
    bool whole = false,
  }) async {
    final result = await _askPrepared({
      'op': 'compare',
      'epoch': _preparedEpoch,
      'model': show.model,
      'whole': whole,
    });
    final raw = result['rows'] as List;
    // What a value means can depend on another one of the same strip.
    final from = <int, Map<String, Object>>{}, to = <int, Map<String, Object>>{};
    for (final row in raw) {
      final ch = row['ch'] as int, param = row['param'] as String;
      (from[ch] ??= {...?engine.params[ch]})[param] = row['from'] as Object;
      (to[ch] ??= {...?engine.params[ch]})[param] = row['to'] as Object;
    }
    return PreparedReview(
      id: result['review'] as int,
      label: result['label'] as String,
      same: result['same'] as int,
      rows: [
        for (final row in raw)
          (
            id: row['id'] as int,
            part: _preparedPart(row['part'] as String),
            strip: row['key'] as String,
            setting: _preparedSetting(row['param'] as String),
            from: _preparedValue(from[row['ch']]!, row['param'] as String),
            to: _preparedValue(to[row['ch']]!, row['param'] as String),
            into: (row['into'] as List).cast<String>(),
            needs: (row['needs'] as List).cast<int>(),
          ),
      ],
      effects: [
        for (final row in result['effects'] as List)
          (
            slot: row['slot'] as int,
            from: row['from'] as String,
            to: row['to'] as String,
            values: row['values'] as int,
            on: row['on'] as bool?,
            strips: {
              for (final control in engine.destinationControls)
                if (control.surface == 'fx_insert' &&
                    control.target ==
                        'fx/${'${row['slot']}'.padLeft(2, '0')}')
                  ...control.members,
            },
          ),
      ],
      lacks: [
        for (final MapEntry(:key, :value) in (result['lacks'] as Map).entries)
          _preparedLack(key as String, (value as List).cast<String>()),
      ],
      strips: {
        for (final row in raw)
          row['key'] as String: _preparedStrip(row['key'] as String),
      },
    );
  }

  static PreparedPart _preparedPart(String name) => PreparedPart.values
      .firstWhere((part) => part.name == name, orElse: () => PreparedPart.other);

  @override
  Future<PreparedOutcome> putPrepared(
    PreparedReview review,
    PreparedChoice choice,
  ) async => _preparedOutcome(
    await _askPrepared({
      'op': 'put',
      'epoch': _preparedEpoch,
      'review': review.id,
      'rows': [for (final row in choice.rows) row.id],
      'effects': choice.effects,
    }),
    review.id,
  );

  @override
  Future<PreparedOutcome> undoPrepared(int review) async => _preparedOutcome(
    await _askPrepared({
      'op': 'undo',
      'epoch': _preparedEpoch,
      'review': review,
    }),
    review,
  );

  PreparedOutcome _preparedOutcome(Map<String, dynamic> result, int review) =>
      PreparedOutcome(
        review: review,
        arrived: result['arrived'] as int,
        missing: [
          for (final row in result['missing'] as List)
            _preparedMissing(row as Map),
        ],
        message: result['message'] as String?,
        overrode: (result['overrode_locks'] as List? ?? const []).length,
        canUndo: result['undo'] == true,
      );

  String _preparedMissing(Map row) {
    final what = switch (row['slot']) {
      final int slot => 'Effect $slot',
      _ =>
        '${_preparedStrip(row['key'] as String)}, '
            '${_preparedSetting(row['param'] as String)}',
    };
    final reason = row['reason'];
    return reason is String && reason.isNotEmpty
        ? '$what: $reason'
        : '$what: The mixer kept its own value';
  }

  int get _preparedEpoch =>
      (canPrepareMixer ? engine.syncEpoch : null) ??
      (throw StateError('Connect the mixer first.'));

  /// A strip as the mixer page calls it, or its number where this mixer does
  /// not have it.
  String _preparedStrip(String key) {
    final strip = engine.strips.where((strip) => strip.key == key).firstOrNull;
    if (strip == null) return key.replaceAll('/', ' ');
    final number = captureNameTarget(strip.ch)?.label ?? key;
    final name = strip.name.trim();
    return name.isEmpty || name == number ? number : '$number, $name';
  }

  String _preparedSetting(String param) {
    final label = switch (param) {
      'fader' => 'Level',
      'mute' => 'Mute',
      'name' => 'Name',
      'color' => 'Color',
      'icon' => 'Icon',
      _ => _presetSettingLabel(param),
    };
    return label.isEmpty
        ? param
        : label.replaceRange(0, 1, label[0].toUpperCase());
  }

  String _preparedValue(Map<String, Object> values, String param) {
    final value = values[param];
    if (value is String) return value.isEmpty ? 'No name' : '“$value”';
    if (value is bool) return value ? 'On' : 'Off';
    if (value is! num) return '-';
    final number = value.toDouble();
    if (param == 'fader') {
      final db = lawForDriver(engine.driver)?.toDb(number);
      return db == null
          ? '${(number * 100).round()}%'
          : db.isFinite
          ? '${db.toStringAsFixed(1)} dB'
          : '-∞ dB';
    }
    final meta = parameterPresentation(engine.parameterMetadata[param], (id) {
      final other = values[id];
      return other is num
          ? other.toDouble()
          : other is bool
          ? (other ? 1 : 0)
          : null;
    });
    final steps = parameterChoices(meta);
    final step = parameterStepIndex(steps, number);
    if (step >= 0) return steps[step].label;
    for (final color in channelColorChoices(meta)) {
      if (color.value == number) return color.label;
    }
    for (final icon in channelIconChoices(meta)) {
      if (icon.value == number) return icon.label;
    }
    if (parameterValueLabel(meta, number) case final label?) return label;
    if (ParameterNumericDisplay.fromMetadata(meta) case final display?) {
      return display.label(number);
    }
    final text = number
        .toStringAsFixed(number.abs() < 10 ? 2 : 1)
        .replaceFirst(RegExp(r'\.?0+$'), '');
    final unit = meta?['unit'];
    return unit is String && unit.isNotEmpty ? '$text $unit' : text;
  }

  String _preparedLack(String what, List<String> places) {
    String strips() => _preparedList(places.map(_preparedStrip).toList());
    if (what.startsWith('param:')) {
      final setting = _preparedSetting(what.substring('param:'.length));
      return '$setting is not on ${strips()}';
    }
    return switch (what) {
      'strip' => 'Not on this mixer: ${strips()}',
      'unread' => 'The mixer did not send all of ${strips()}',
      'model' => 'Another processor is loaded on ${strips()}',
      'effect' => 'This mixer has no effect ${_preparedList(places)}',
      'effect_unread' =>
        'The mixer did not send effect ${_preparedList(places)}',
      _ => 'Not on this mixer: ${_preparedList(places)}',
    };
  }

  static String _preparedList(List<String> names) => names.length <= 4
      ? names.join(', ')
      : '${names.take(3).join(', ')} and ${names.length - 3} more';

  Future<Map<String, dynamic>> _askPrepared(Map<String, dynamic> action) {
    if (_preparedClosed) throw StateError('The engine was closed.');
    if (_pendingPrepared.isNotEmpty) {
      throw StateError('Wait until this is done.');
    }
    final id =
        'prepare-${DateTime.now().microsecondsSinceEpoch}-${++_preparedSequence}';
    // A whole mixer can take a while to read or to write.
    final pending = _PreparedRequest(_clientId, _nowMs() + 120000);
    _pendingPrepared[id] = pending;
    unawaited(
      _command(_clientId, Cmds.prepare(id, action)).catchError((Object error) {
        _failPrepared(id, plainError(error));
      }),
    );
    return pending.done.future;
  }

  void _failPrepared(String id, String message) =>
      _pendingPrepared.remove(id)?.done.completeError(StateError(message));

  @override
  void _receivePrepared(Map<String, dynamic> frame) {
    final id = frame['request_id'];
    final pending = _pendingPrepared[id];
    if (id is! String || pending == null) return;
    final result = frame['result'];
    if (result is Map<String, dynamic> && result['ok'] == true) {
      _pendingPrepared.remove(id);
      pending.done.complete(result);
      return;
    }
    final reason = result is Map ? result['message'] : null;
    _failPrepared(id, reason is String ? reason : _preparedOdd);
  }

  @override
  void _pollPrepared(double now) {
    if (_pendingPrepared.isEmpty) return;
    for (final MapEntry(:key, :value) in _pendingPrepared.entries.toList()) {
      if (value.client != _clientId) {
        _failPrepared(key, 'The connection changed. Check the mixer.');
      } else if (now >= value.deadline) {
        _failPrepared(key, 'No answer. Check the mixer.');
      }
    }
  }

  void _closePrepared() {
    _preparedClosed = true;
    for (final id in _pendingPrepared.keys.toList()) {
      _failPrepared(id, 'The engine was closed.');
    }
  }
}
