part of 'app_store.dart';

abstract interface class _AppStorePreparedContract
    implements PreparedShowStore {
  void _pollPrepared(double now);
  void _receivePrepared(Map<String, dynamic> frame);
  void _interruptPrepared(String message);
  bool _refusePrepared(String id, String message);
}

class _PreparedRequest {
  final String client;

  /// Null for work on the mixer. The engine ends it, or somebody stops it.
  final double? deadline;
  final PreparedProgress? progress;
  final done = Completer<Map<String, dynamic>>();
  _PreparedRequest(this.client, this.deadline, this.progress);
}

const _preparedOdd = 'The answer about this prepared show cannot be read.';

/// Shows made without a mixer. The engine keeps them and does the comparing
/// and writing. Here its answers become words.
mixin _AppStorePrepared on _AppStoreContext {
  final _pendingPrepared = <String, _PreparedRequest>{};
  int _preparedSequence = 0;
  bool _preparedClosed = false;

  /// The strips and settings that this mixer lacks, as the engine names them.
  Map<String, String> _preparedNames = const {};

  /// What can be taken back, on which connection.
  ({int review, Object session})? _preparedBack;

  @override
  bool get canPrepareMixer =>
      !engine.noMixer &&
      engine.connected &&
      engine.functions?.contains('prepared_shows') == true &&
      engine.clientPolicy?.allowsSharedChanges != false;

  @override
  String? get preparedHeld => engine.clientPolicy?.allowRecall == false
      ? 'View only'
      : blockedAccess.isNotEmpty
      ? 'View only · Access limits'
      : null;

  @override
  Object get preparedSession =>
      (_clientId, engine.driver, engine.syncEpoch, canPrepareMixer);

  @override
  String get preparedDriver => engine.driver;

  @override
  int? get preparedUndo => switch (_preparedBack) {
    (:final review, :final session) when session == preparedSession => review,
    _ => null,
  };

  void _keepPreparedUndo(int? review) {
    final before = preparedUndo;
    _preparedBack = review == null
        ? null
        : (review: review, session: preparedSession);
    if (before != preparedUndo) notifyListeners();
  }

  @override
  Future<List<PreparedModel>> preparedModels() async {
    final result = await _askPrepared({'op': 'models'});
    // Another device may have sent it, or this one lost the answer.
    if (canPrepareMixer) _keepPreparedUndo(result['undo'] as int?);
    return _preparedRows(result);
  }

  @override
  Future<List<PreparedModel>> discardPrepared(PreparedModel show) async =>
      _preparedRows(
        await _askPrepared({
          'op': 'discard',
          'driver': show.driver,
          'model': show.model,
        }),
      );

  /// Every prepared show that has something in it.
  Future<List<PreparedCopy>> readPrepared() async =>
      _preparedCopies(await _askPrepared({'op': 'read'}));

  static List<PreparedCopy> _preparedCopies(Map<String, dynamic> result) => [
    for (final row in result['shows'] as List)
      PreparedCopy.fromJson(row as Map<String, dynamic>),
  ];

  /// What the [shows] of a backup meet here.
  Future<PreparedMeeting> meetPrepared(List<PreparedCopy> shows) async {
    final result = await _askPrepared({'op': 'read'});
    final here = _preparedCopies(result), models = _preparedRows(result);
    final both = <({PreparedCopy here, PreparedCopy backup, bool open})>[];
    final unknown = <PreparedCopy>[];
    for (final show in shows) {
      final model = models
          .where((m) => m.driver == show.driver && m.model == show.model)
          .firstOrNull;
      if (model == null) {
        unknown.add(show);
        continue;
      }
      final present = here.where(show.sameModel).firstOrNull;
      if (present != null && !present.sameShow(show)) {
        both.add((here: present, backup: show, open: model.open));
      }
    }
    return PreparedMeeting(both: both, unknown: unknown);
  }

  /// Puts [shows] in their places. Where another one is, it stays unless it
  /// is in [replacing].
  Future<void> restorePrepared(
    List<PreparedCopy> shows, {
    Set<PreparedCopy> replacing = const {},
  }) async {
    final models = await preparedModels();
    await _askPrepared({
      'op': 'restore',
      'shows': [
        for (final show in shows)
          if (models.any(
            (m) => m.driver == show.driver && m.model == show.model,
          ))
            {
              'driver': show.driver,
              'model': show.model,
              'show': show.show,
              if (replacing.contains(show)) 'replace': true,
            },
      ],
    });
  }

  static List<PreparedModel> _preparedRows(Map<String, dynamic> result) => [
    for (final row in result['models'] as List)
      (
        driver: row['driver'] as String,
        model: row['model'] as String,
        label: row['label'] as String,
        edits: row['edits'] as int,
        taken: row['taken'] == true,
        open: row['open'] == true,
        problem: switch (row) {
          {'problem': final String text} => text,
          {'unsaved': true} => 'The last changes are not saved',
          {'aside': final String name} =>
            'The saved file could not be read. It is kept as $name',
          _ => null,
        },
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
    List<String> protected = const [],
  }) async {
    final result = await _askPrepared({
      'op': 'compare',
      'epoch': _preparedEpoch,
      'model': show.model,
      'whole': whole,
      if (protected.isNotEmpty) 'protected': protected,
    });
    return _preparedReview(result);
  }

  @override
  Future<PreparedReview> preparedBack() async => _preparedReview(
    await _askPrepared({'op': 'undoable', 'epoch': _preparedEpoch}),
  );

  PreparedReview _preparedReview(Map<String, dynamic> result) {
    _preparedNames = (result['names'] as Map? ?? const {}).cast();
    final raw = result['rows'] as List;
    List<String> strips(Map row) => [
      row['key'] as String,
      ...(row['with'] as List).cast<String>(),
    ];
    // Strips that the mixer changes together are one place.
    final together = <String, Set<String>>{};
    for (final row in raw) {
      final all = {
        for (final key in strips(row as Map)) ...together[key] ?? {key},
      };
      for (final key in all) {
        together[key] = all;
      }
    }
    final order = {
      for (final (index, strip) in engine.strips.indexed) strip.key: index,
    };
    final places = <String, PreparedPlace>{};
    for (final keys in together.values) {
      final sorted = keys.toList()
        ..sort((a, b) => (order[a] ?? -1).compareTo(order[b] ?? -1));
      final id = sorted.join(' ');
      places[id] ??= (id: id, label: _preparedStrips(sorted), keys: sorted);
    }
    final placeOf = {
      for (final place in places.values)
        for (final key in place.keys) key: place.id,
    };
    // Most changes are of a strip that had one before.
    final titles = <String, String>{};
    String title(List<String> keys) =>
        titles[keys.join(' ')] ??= _preparedStrips(keys);
    // What a value means can depend on another one of the same strip.
    final from = <int, Map<String, Object>>{},
        to = <int, Map<String, Object>>{};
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
            place: placeOf[row['key']]!,
            title: title(strips(row as Map)),
            setting: _preparedSetting(row['param'] as String),
            from: _preparedValue(from[row['ch']]!, row['param'] as String),
            to: _preparedValue(to[row['ch']]!, row['param'] as String),
            needs: (row['needs'] as List).cast<int>(),
            reaches: (row['reaches'] as List).cast<String>(),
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
            reaches: (row['reaches'] as List).cast<String>(),
          ),
      ],
      lacks: [
        for (final MapEntry(:key, :value) in (result['lacks'] as Map).entries)
          _preparedLack(key as String, (value as List).cast<String>()),
      ],
      places: places.values.toList(),
    );
  }

  static PreparedPart _preparedPart(String name) =>
      PreparedPart.values.firstWhere(
        (part) => part.name == name,
        orElse: () => PreparedPart.other,
      );

  @override
  Future<PreparedOutcome> putPrepared(
    PreparedReview review,
    PreparedChoice choice,
    PreparedProgress progress,
  ) async => _preparedOutcome(
    await _askPrepared({
      'op': 'put',
      'epoch': _preparedEpoch,
      'review': review.id,
      'rows': [for (final row in choice.rows) row.id],
      'effects': choice.effects,
      if (choice.closed.isNotEmpty) 'protected': choice.closed.toList(),
    }, progress),
    review.id,
    undone: false,
  );

  @override
  Future<PreparedOutcome> undoPrepared(
    int review,
    PreparedProgress progress,
  ) async => _preparedOutcome(
    await _askPrepared({
      'op': 'undo',
      'epoch': _preparedEpoch,
      'review': review,
    }, progress),
    review,
    undone: true,
  );

  @override
  int preparedLocks(PreparedReview review, PreparedChoice choice) {
    final places = {for (final row in choice.rows) row.place};
    final keys = {
      for (final place in review.places)
        if (places.contains(place.id)) ...place.keys,
    };
    return engine.strips.where((strip) {
      final holder = engine.locks[strip.ch];
      return holder != null && holder != _clientId && keys.contains(strip.key);
    }).length;
  }

  PreparedOutcome _preparedOutcome(
    Map<String, dynamic> result,
    int review, {
    required bool undone,
  }) {
    final canUndo = result['undo'] == true;
    _keepPreparedUndo(canUndo ? review : null);
    final missing = <String, List<String>>{};
    var untried = 0;
    for (final row in result['missing'] as List) {
      if ((row as Map)['untried'] == true) {
        untried++;
        continue;
      }
      final (what, reason) = _preparedMissing(row);
      (missing[reason] ??= []).add(what);
    }
    return PreparedOutcome(
      review: review,
      arrived: result['arrived'] as int,
      total: result['total'] as int,
      missing: missing,
      untried: untried,
      message: switch (result['message']) {
        final String said => plainMessage(said),
        _ => null,
      },
      overrode: (result['overrode_locks'] as List? ?? const []).length,
      undone: undone,
      canUndo: canUndo,
    );
  }

  @override
  void stopPrepared() {
    for (final MapEntry(:key, :value) in _pendingPrepared.entries) {
      if (value.deadline != null) continue;
      unawaited(
        _command(
          value.client,
          jsonEncode({'cmd': 'native_library_cancel', 'request_id': key}),
        ).catchError((Object _) {}),
      );
    }
  }

  @override
  void savePrepared() {
    if (!engine.prepared || _pendingPrepared.isNotEmpty || _preparedClosed) {
      return;
    }
    // The list has the open show in it as it is saved.
    unawaited(
      _askPrepared({'op': 'models'}).then<void>((_) {}, onError: (Object _) {}),
    );
  }

  /// What did not arrive, and why.
  (String, String) _preparedMissing(Map row) {
    final what = switch (row['slot']) {
      final int slot => 'Effect $slot',
      _ =>
        '${_preparedStrips([row['key'] as String, ...(row['with'] as List).cast<String>()])}, '
            '${_preparedSetting(row['param'] as String)}',
    };
    if (row['because'] case {
      'key': final String key,
      'param': final String param,
    }) {
      return (
        '$what, needs ${_preparedSetting(param)} of ${_preparedStrip(key)}',
        'Not sent without another setting',
      );
    }
    final reason = row['reason'];
    return (
      what,
      reason is String && reason.isNotEmpty
          ? plainMessage(reason)
          : 'The mixer kept its own value',
    );
  }

  int get _preparedEpoch =>
      (canPrepareMixer ? engine.syncEpoch : null) ??
      (throw StateError('Connect the mixer first.'));

  /// A strip as the mixer page calls it. One that this mixer does not have is
  /// called as on the mixer of the show.
  String _preparedStrip(String key) => _preparedStrips([key]);

  /// Strips that belong together, such as Channel 1 + 2.
  String _preparedStrips(List<String> keys) {
    final numbers = <String>[];
    final names = <String>{};
    for (final key in keys) {
      final strip = engine.strips.where((s) => s.key == key).firstOrNull;
      final number = strip == null
          ? _preparedNames[key] ?? plainKey(key)
          : captureNameTarget(strip.ch)?.label ?? plainKey(key);
      final cut = number.lastIndexOf(' ') + 1;
      final first = numbers.firstOrNull;
      numbers.add(
        cut > 0 && first != null && first.startsWith(number.substring(0, cut))
            ? number.substring(cut)
            : number,
      );
      final name = strip == null ? '' : engine.givenName(strip);
      if (name.isNotEmpty) names.add(name);
    }
    return [
      numbers.join(' + '),
      if (names.isNotEmpty) names.join(' + '),
    ].join(', ');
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

  /// A setting that a recall names, in plain words.
  String settingName(String field) => switch (field) {
    'pan' => 'Pan',
    'lr_assign' => 'Main assign',
    'polarity' => 'Polarity',
    'source' => 'Source',
    'eq_on' => 'EQ',
    'hpf_on' => 'High pass',
    'gate_on' => 'Gate',
    'comp_on' => 'Compressor',
    'automix' => 'Automix',
    'dca_groups' => '${_dcaWord ?? 'DCA'} groups',
    'mute_groups' => 'Mute groups',
    'monitor' => 'Monitor',
    'routing' => 'Routing',
    'mixer' => 'Mixer settings',
    _ => _preparedSetting(field),
  };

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
      final id = what.substring('param:'.length);
      return '${_preparedNames[id] ?? _preparedSetting(id)} is not on '
          '${strips()}';
    }
    if (what.startsWith('pair:')) {
      final setting = _preparedSetting(what.substring('pair:'.length));
      return '$setting differs in the show, but the mixer links ${strips()}';
    }
    return switch (what) {
      'strip' => 'Not on this mixer: ${strips()}',
      'unread' => 'The mixer did not send all of ${strips()}',
      'model' => 'Another processor is loaded on ${strips()}',
      'value' => 'Values that do not fit, on ${strips()}',
      'effect_value' =>
        'Values that do not fit, in effect ${_preparedList(places)}',
      'effect' => 'This mixer has no effect ${_preparedList(places)}',
      'effect_unread' =>
        'The mixer did not send effect ${_preparedList(places)}',
      _ => 'Not on this mixer: ${_preparedList(places)}',
    };
  }

  static String _preparedList(List<String> names) => names.length <= 4
      ? names.join(', ')
      : '${names.take(3).join(', ')} and ${names.length - 3} more';

  /// One after the other. What came before ends by itself, or was stopped.
  Future<Map<String, dynamic>> _askPrepared(
    Map<String, dynamic> action, [
    PreparedProgress? progress,
  ]) async {
    while (_pendingPrepared.isNotEmpty) {
      final before = _pendingPrepared.values.first;
      await before.done.future.then<void>((_) {}, onError: (Object _) {});
    }
    if (_preparedClosed) throw StateError('The connection was closed.');
    final id =
        'prepare-${DateTime.now().microsecondsSinceEpoch}-${++_preparedSequence}';
    // A whole mixer can take a while, which nobody here can foresee.
    final files = const {
      'models',
      'discard',
      'read',
      'restore',
    }.contains(action['op']);
    final pending = _PreparedRequest(
      _clientId,
      files ? _nowMs() + 10000 : null,
      progress,
    );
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
    if (frame['type'] == 'prepare_progress') {
      if (frame case {'done': final int done, 'total': final int total}) {
        pending.progress?.call(done, total);
      }
      return;
    }
    final result = frame['result'];
    if (result is Map<String, dynamic> && result['ok'] == true) {
      _pendingPrepared.remove(id);
      pending.done.complete(result);
      return;
    }
    final reason = result is Map ? result['message'] : null;
    _failPrepared(id, reason is String ? plainMessage(reason) : _preparedOdd);
  }

  @override
  bool _refusePrepared(String id, String message) {
    if (!_pendingPrepared.containsKey(id)) return false;
    _failPrepared(id, message);
    return true;
  }

  @override
  void _pollPrepared(double now) {
    if (_pendingPrepared.isEmpty) return;
    for (final MapEntry(:key, :value) in _pendingPrepared.entries.toList()) {
      if (value.client != _clientId) {
        _failPrepared(key, 'The connection changed. Check the mixer.');
      } else if (value.deadline case final deadline? when now >= deadline) {
        _failPrepared(key, 'No answer. Try again.');
      }
    }
  }

  /// The answers were on their way over a connection that is gone.
  @override
  void _interruptPrepared(String message) {
    for (final id in _pendingPrepared.keys.toList()) {
      _failPrepared(id, message);
    }
  }

  void _closePrepared() {
    _preparedClosed = true;
    _interruptPrepared('The connection was closed.');
  }
}
