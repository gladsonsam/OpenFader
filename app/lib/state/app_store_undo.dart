part of 'app_store.dart';

/// A control on a channel, or the level or mute of an output that has no
/// channel of its own. That one is known by [output].
typedef _UndoKey = ({int? ch, String output, String field});

/// What a control was before a change that was made here, and after it.
/// [moved] are the channels that a change of it moved, more than one for a
/// linked pair.
typedef _UndoValue = ({
  _UndoKey key,
  Object before,
  Object after,
  List<int>? moved,
});

/// A change that can still go on.
class _OpenChange {
  /// The part of the channel it is in, such as one band of the EQ.
  final String part;

  /// Put here from another channel, by [_AppStoreSharedSettings.applySetting].
  final bool shared;

  /// The press of a button that made it, see [_AppStoreUndo.asOneChange].
  Object? press;
  final before = <_UndoKey, Object>{};

  /// What was sent and not confirmed. Another value there is not from here.
  (_UndoKey, Object)? unsure;
  double at = 0;

  /// What the mixer made of it, read as soon as it has answered. What somebody
  /// else moves after that is no part of it.
  List<_UndoValue>? values;

  /// For the step, see [_UndoStep].
  final String? name, stays;
  _OpenChange(this.part, this.shared, {this.name, this.stays});
}

class _UndoStep {
  final String part;
  final List<_UndoValue> values;
  final Object? press;

  /// What it did as a whole, where that says more than its parts.
  final String? name;

  /// What it changed too and cannot be taken back.
  final String? stays;
  _UndoStep(this.part, this.values, [this.press, this.name, this.stays]);
}

abstract interface class _AppStoreUndoContract {
  void _noteUndoWrite(Map command);
  void _noteUndoMaster(String output, String field, Object? before);
  void _noteUndoIcon(int ch, Object before);
  void _noteUndoSends(
    String name,
    List<({String key, String field, Object before, Object after})> sends, {
    List<String> muted = const [],
  });
  void _noteUndoPaste(
    String name,
    int ch,
    Map<String, Object?> before, {
    required int run,
    (String, Object)? unsure,
  });
  int get _undoRun;
  void _pollUndo(double now);
  void _dropClosedUndo();
  void _clearUndo();
}

/// Takes back what was changed on this device, the last change first. A change
/// of a whole mix is one step, and so are a paste and a preset on a channel.
/// Output presets, groups and recalls have their own commands and are not kept
/// here. What they change is seen as a change since, and stays.
mixin _AppStoreUndo on _AppStoreContext {
  static const _mostSteps = 50, _restMs = 500.0, _echoMs = 200.0;

  /// Set by the shell. A drag that pauses is still the same drag.
  bool Function()? fingersDown;

  final _undoName = ValueNotifier<String?>(null);

  /// What [undoChange] takes back next, or null.
  ValueListenable<String?> get undoName => _undoName;

  final _openChanges = <String, _OpenChange>{};
  final _undoSteps = <_UndoStep>[];
  final _undoAsked = <Completer<String?>>[];
  bool _undoing = false;

  /// What is put back now by another way than a setting.
  _UndoKey? _undoingKey;

  /// The button that is or was last pressed, and what tells this press from
  /// another one.
  ({Object button, Object press})? _undoPress;

  /// All that [run] changes is taken back in one go, also what it only does
  /// later. Another press of [button] under the same finger belongs to it. With
  /// [once] the button is only for this change, and all that is run with it
  /// belongs to it, also what puts it back.
  T asOneChange<T>(Object button, T Function() run, {bool once = false}) {
    if (once) return runZoned(run, zoneValues: {#undoPress: button});
    final last = _undoPress;
    final press = last != null && identical(last.button, button)
        ? last.press
        : Object();
    _undoPress = (button: button, press: press);
    return runZoned(run, zoneValues: {#undoPress: press});
  }

  /// Counts how often the list was emptied.
  @override
  int _undoRun = 0;

  static final _undoFields = RegExp(
    r'^(fader|mute|pan'
    r'|send\d+_(level|on|pan)|(aux|fx)\d+_(level|mute|pan)'
    r'|(eq\d*|geq\d*|hpf|lpf|gate|comp)_\w+'
    r'|name|color|icon|dca\d+_assign|mute_group:\d+)$',
  );
  static final _undoPart = RegExp(r'^(eq\d+|hpf|lpf)_');

  /// The icon that this device shows for a channel. It is no setting of the
  /// mixer.
  static const _ownIcon = 'own_icon';

  /// Never preamps, sources, links, taps or where a channel goes to. The key of
  /// a gate or compressor is a source too.
  bool _canUndo(String field) =>
      _undoFields.hasMatch(field) &&
      !field.endsWith('_key_src') &&
      !_choosesInput(field);

  /// Recalls change everything, so nothing before them can be taken back.
  static bool _recalls(Map command) => switch (command['cmd']) {
    'recall_scene' ||
    'scene_recall' ||
    'local_library_recall' ||
    'offline_push' => true,
    'prepare' => switch (command['action']) {
      {'op': 'put' || 'undo'} => true,
      _ => false,
    },
    'native_library' => switch (command['action']) {
      {'op': 'recall' || 'import_archive'} => true,
      _ => false,
    },
    _ => false,
  };

  @override
  void _noteUndoWrite(Map command) {
    if (_recalls(command)) return _clearUndo();
    final ch = command['ch'];
    final (Object? field, Object? value) = switch (command['cmd']) {
      'fader' => ('fader', command['value']),
      'mute' => ('mute', command['muted']),
      'param' || 'param_guarded' => (command['field'], command['value']),
      'mute_group_assign' => (
        'mute_group:${command['group']}',
        command['member'],
      ),
      _ => (null, null),
    };
    if (ch is! int || field is! String) return;
    if (_undoingKey == (ch: ch, output: '', field: field)) return;
    final edit = _settingEdit;
    final applied =
        edit != null &&
        edit.target.channel == ch &&
        edit.field == field &&
        sameSetting(edit.value, value);
    if (applied && _undoing) return;
    final expect = command['expect'];
    final others = expect is Map ? expect['coedit'] : null;
    final part = _undoPart.firstMatch(field)?[1] ?? field;
    final id = '$ch:$part';
    final change = _openChanges[id] ?? _OpenChange(part, applied);
    for (final id in {
      field,
      if (others is String) ...(jsonDecode(others) as Map).keys.cast<String>(),
    }) {
      // While the mixer is read again, what was shown is what comes back.
      final before = _canUndo(id)
          ? _undoValue((ch: ch, output: '', field: id)) ??
                (_maps.confirmed[ch]?[id])
          : null;
      if (before == null) continue;
      change.before.putIfAbsent((ch: ch, output: '', field: id), () => before);
    }
    if (change.before.isEmpty) return;
    change.press ??= Zone.current[#undoPress];
    change
      ..at = _nowMs()
      ..values = null;
    _openChanges[id] = change;
  }

  /// Called with the value before the preview of the change replaces it.
  @override
  void _noteUndoMaster(String output, String field, Object? before) {
    final id = '$output:$field';
    final change = _openChanges[id] ?? _OpenChange(field, false);
    if (before != null) {
      change.before.putIfAbsent((
        ch: null,
        output: output,
        field: field,
      ), () => before);
    }
    if (change.before.isEmpty) return;
    change.press ??= Zone.current[#undoPress];
    change
      ..at = _nowMs()
      ..values = null;
    _openChanges[id] = change;
  }

  /// Called once another icon is saved, before the mixer gets it as well.
  @override
  void _noteUndoIcon(int ch, Object before) {
    final key = (ch: ch, output: '', field: _ownIcon);
    if (_undoingKey == key) return;
    final id = '$ch:icon';
    final change = _openChanges[id] ?? _OpenChange('icon', false);
    change.before.putIfAbsent(key, () => before);
    change.press ??= Zone.current[#undoPress];
    change
      ..at = _nowMs()
      ..values = null;
    _openChanges[id] = change;
  }

  /// Processing that was put on [ch] in one go. [name] stands before the name
  /// of the channel. [before] is what the mixer had, in the order of the change,
  /// for what was sent only. The mixer did not confirm [unsure]. [run] is the
  /// [_undoRun] in which it began, as a recall since then counts more.
  @override
  void _noteUndoPaste(
    String name,
    int ch,
    Map<String, Object?> before, {
    required int run,
    (String, Object)? unsure,
  }) {
    if (run != _undoRun) return;
    final change = _OpenChange(
      'paste',
      false,
      name: '$name ${_undoChannelName(ch)}',
      stays: before.keys.any((field) => field.endsWith('_key_src'))
          ? 'the key source'
          : null,
    )..at = _nowMs();
    for (final MapEntry(key: field, :value) in before.entries) {
      if (value != null && _canUndo(field)) {
        change.before[(ch: ch, output: '', field: field)] = value;
      }
    }
    if (change.before.isEmpty) return;
    if (unsure case (final field, final value)) {
      change.unsure = ((ch: ch, output: '', field: field), value);
    }
    // A paste over a paste that has not come to rest is a change of its own.
    _openChanges['$ch:paste:${change.at}'] = change;
  }

  /// Sends that the mixer confirmed to have changed in one go. They are put back
  /// in the order given here, and then the mixes that were [muted] for it.
  @override
  void _noteUndoSends(
    String name,
    List<({String key, String field, Object before, Object after})> sends, {
    List<String> muted = const [],
  }) {
    final channels = {for (final strip in engine.strips) strip.key: strip.ch};
    final values = <_UndoValue>[
      for (final send in sends)
        if (channels[send.key] case final ch?)
          (
            key: (ch: ch, output: '', field: send.field),
            before: send.before,
            after: send.after,
            moved: _undoMoves((ch: ch, output: '', field: send.field)),
          ),
      for (final output in muted)
        if ((ch: null, output: output, field: 'mute') case final _UndoKey key
            when (_outputIndex(output, 'bus') ??
                        _outputIndex(output, 'subgroup')) !=
                    null &&
                _undoValue(key) != null)
          (key: key, before: false, after: true, moved: null),
    ];
    if (values.isEmpty) return;
    _undoSteps.add(_UndoStep('sends', values, null, name));
    if (_undoSteps.length > _mostSteps) _undoSteps.removeAt(0);
    _nameUndo();
  }

  List<int>? _undoMoves(_UndoKey key) =>
      key.ch == null ? null : _inputScope(key.ch!, key.field)?.members;

  static final _undoMuteGroup = RegExp(r'^mute_group:(\d+)$');

  /// The mute group that [key] is about, or null.
  static int? _undoGroup(_UndoKey key) {
    final group = _undoMuteGroup.firstMatch(key.field)?[1];
    return group == null ? null : int.parse(group);
  }

  Object? _undoValue(_UndoKey key) {
    final ch = key.ch;
    if (ch != null) {
      if (_undoGroup(key) case final group?) {
        return engine.muteGroupAssign['$ch:$group'];
      }
      if (key.field != _ownIcon) return settingOf(ch, key.field);
      final target = captureNameTarget(ch);
      return target == null ? null : iconForChannel(target);
    }
    final group = _outputIndex(key.output, 'subgroup');
    final bus = _outputIndex(key.output, 'bus');
    final mute = key.field == 'mute';
    return group != null
        ? (mute ? engine.subgroupMuted[group] : engine.subgroupFaders[group])
        : bus != null
        ? (mute ? engine.busMuted[bus] : engine.busFaders[bus])
        : mute
        ? engine.mainMuted
        : engine.mainFader;
  }

  /// Keeps the changes that came to rest. With [atOnce] they only wait for the
  /// answer of the mixer.
  void _settleUndo(double now, {required bool atOnce}) {
    final held = !atOnce && fingersDown?.call() == true;
    for (final MapEntry(key: id, value: change)
        in _openChanges.entries.toList()) {
      if (change.before.keys.any(
        (key) => key.ch != null && ps.isPending(_maps, key.ch!, key.field),
      )) {
        change
          ..at = now
          ..values = null;
        continue;
      }
      final rested = now - change.at;
      if (rested < _echoMs) continue;
      final values = change.values ?? <_UndoValue>[
        for (final MapEntry(:key, value: before) in change.before.entries)
          if (_undoValue(key) case final after?
              when !sameSetting(after, before) &&
                  (change.unsure?.$1 != key ||
                      sameSetting(after, change.unsure?.$2)))
            (
              key: key,
              before: before,
              after: after,
              moved: _undoMoves(key),
            ),
      ];
      if (values.isNotEmpty) change.values = values;
      if (held || !atOnce && rested < _restMs) continue;
      if (values.isEmpty && rested < ps.confirmTimeoutMs) continue;
      _openChanges.remove(id);
      if (values.isNotEmpty) _keepUndo(change, values);
    }
  }

  void _keepUndo(_OpenChange change, List<_UndoValue> values) {
    if (change.shared) {
      // Something else took a change back, so there is nothing left of it.
      values.removeWhere(_wasTakenBack);
      final last = _undoSteps.lastOrNull;
      if (values.isEmpty) return _nameUndo();
      if (last != null && last.part == change.part) {
        last.values.addAll(values);
        return _nameUndo();
      }
    }
    final press = change.press;
    if (press != null) {
      for (final step in _undoSteps) {
        if (step.press != press) continue;
        _addToStep(step, values);
        if (step.values.isEmpty) _undoSteps.remove(step);
        return _nameUndo();
      }
    }
    _undoSteps.add(
      _UndoStep(change.part, values, press, change.name, change.stays),
    );
    if (_undoSteps.length > _mostSteps) _undoSteps.removeAt(0);
    _nameUndo();
  }

  /// A control that changed again keeps the value from before the first time.
  static void _addToStep(_UndoStep step, List<_UndoValue> values) {
    for (final value in values) {
      final at = step.values.indexWhere((old) => old.key == value.key);
      if (at < 0) {
        step.values.add(value);
        continue;
      }
      final before = step.values[at].before;
      if (sameSetting(before, value.after)) {
        step.values.removeAt(at);
      } else {
        step.values[at] = (
          key: value.key,
          before: before,
          after: value.after,
          moved: value.moved,
        );
      }
    }
  }

  bool _wasTakenBack(_UndoValue value) {
    for (final step in _undoSteps.reversed) {
      final at = step.values.lastIndexWhere((old) => old.key == value.key);
      if (at < 0) continue;
      final old = step.values[at];
      if (!sameSetting(old.before, value.after) ||
          !sameSetting(old.after, value.before)) {
        return false;
      }
      step.values.removeAt(at);
      if (step.values.isEmpty) _undoSteps.remove(step);
      return true;
    }
    return false;
  }

  /// Whether this device may still change [key], whatever the mixer does now.
  bool _undoOpen(_UndoKey key) {
    final ch = key.ch, policy = engine.clientPolicy;
    final fader = key.field == 'fader';
    if (ch == null) return _undoMasterOpen(key.output, fader: fader);
    final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
    if (strip == null) return false;
    if (_undoGroup(key) case final group?) {
      return _groupOpen(strip.key, 'mgroup', group);
    }
    final field = key.field == _ownIcon ? 'icon' : key.field;
    return accessTargetAllowed(strip.key) &&
        _accessParamAllowed(ch, field, lasting: true) &&
        !(fader && policy?.allowMainFaders == false);
  }

  bool _undoMasterOpen(String output, {required bool fader}) {
    final policy = engine.clientPolicy;
    return accessTargetAllowed(output) &&
        (policy == null ||
            _ownMix(output) ||
            policy.allowMain && !(fader && !policy.allowMainFaders));
  }

  /// After the access of this device changed. What it may not change any more
  /// is not offered, and does not stand in the way of an older change.
  @override
  void _dropClosedUndo() {
    if (engine.clientPolicy?.waiting == true) return;
    for (final change in _openChanges.values) {
      change
        ..before.removeWhere((key, _) => !_undoOpen(key))
        ..values?.removeWhere((value) => !_undoOpen(value.key));
    }
    _openChanges.removeWhere((_, change) => change.before.isEmpty);
    for (final step in _undoSteps) {
      step.values.removeWhere((value) => !_undoOpen(value.key));
    }
    _undoSteps.removeWhere((step) => step.values.isEmpty);
    _nameUndo();
  }

  void _nameUndo() {
    final step = _undoSteps.lastOrNull;
    _undoName.value = step == null ? null : _stepName(step);
  }

  String _stepName(_UndoStep step) {
    if (step.name case final name?) return name;
    final key = step.values.first.key;
    final places = {for (final v in step.values) (v.key.ch, v.key.output)};
    final who = places.length > 1
        ? '${places.length} channels'
        : key.ch == null
        ? _outputName(key.output)
        : _undoChannelName(key.ch!);
    final what = {for (final v in step.values) _undoWhat(v.key.field)};
    if (what.length > 1) return '${step.values.length} changes';
    return '$who ${what.single}';
  }

  String _undoChannelName(int ch) {
    final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
    return strip == null ? '${ch + 1}' : engine.stripName(strip);
  }

  /// An output as the list of mixes calls it.
  String _outputName(String output) {
    for (final row in busRows) {
      if (_processingTargetForAccessBus(row.id) == output) return row.name;
    }
    final strip = engine.strips.where((s) => s.key == output).firstOrNull;
    return strip == null ? plainKey(output) : engine.stripName(strip);
  }

  static final _undoSend = RegExp(r'^send(\d+)_(\w+)$');

  String _undoWhat(String field) {
    if (_undoSend.firstMatch(field) case final send?) {
      final slot = int.parse(send[1]!);
      final to = _sendDestination(slot);
      final mix = to == null ? 'mix $slot' : _outputName(to.$2 ?? to.$1);
      return switch (send[2]) {
        'pan' => 'pan to $mix',
        'on' => 'mute to $mix',
        'tap' => 'pre/post to $mix',
        _ => 'send to $mix',
      };
    }
    if (field.endsWith('_assign') || field.startsWith('mute_group:')) {
      return _assignmentLabel(field);
    }
    return switch (field.split('_').first) {
      'name' => 'name',
      'color' => 'color',
      'icon' || 'own' => 'icon',
      'fader' => 'fader',
      'mute' => 'mute',
      'pan' => 'pan',
      'hpf' => 'low cut',
      'lpf' => 'high cut',
      'gate' => 'gate',
      'comp' => 'compressor',
      final eq when eq.startsWith('eq') || eq.startsWith('geq') => 'EQ',
      _ => 'send',
    };
  }

  /// Takes back the last change. Ends when the mixer has done it, with what
  /// went wrong.
  Future<String?> undoChange() {
    if (_undoSteps.isEmpty && _openChanges.isEmpty ||
        _undoAsked.length >= _mostSteps) {
      return Future.value();
    }
    final asked = Completer<String?>();
    _undoAsked.add(asked);
    _pollUndo(_nowMs());
    return asked.future;
  }

  @override
  void _pollUndo(double now) {
    if (fingersDown?.call() != true) _undoPress = null;
    if (_openChanges.isNotEmpty) {
      _settleUndo(now, atOnce: _undoAsked.isNotEmpty);
    }
    if (_undoAsked.isEmpty || _undoing) return;
    // A setting that goes to other channels now is done first.
    if (_openChanges.isNotEmpty || _settingEdit != null) return;
    if (_undoSteps.isEmpty) return _answerUndo();
    final asked = _undoAsked.removeAt(0);
    final step = _undoSteps.removeLast();
    _nameUndo();
    _undoing = true;
    unawaited(
      _takeBack(step)
          .catchError((Object error) => plainError(error))
          .then((error) {
            _undoing = false;
            asked.complete(error);
          }),
    );
  }

  void _answerUndo() {
    final asked = _undoAsked.toList();
    _undoAsked.clear();
    for (final one in asked) {
      one.complete(null);
    }
  }

  /// The mixer may still do these, or do them the next time.
  static const _undoLater = {'Not confirmed', 'Not read', 'Not possible now'};

  Future<String?> _takeBack(_UndoStep step) async {
    final run = _undoRun, place = _undoSteps.length;
    final name = _stepName(step);
    if (step.values.any((value) => _undoValue(value.key) == null)) {
      _undoSteps.add(step);
      _dropClosedUndo();
      return 'Not undone: $name is not read yet.';
    }
    var stayed = 0;
    String? failed;
    for (final value in step.values) {
      final key = value.key, now = _undoValue(key);
      if (sameSetting(now, value.before)) continue;
      // A mix that was muted for a copy only opens with its own sends.
      if (key.ch == null &&
          step.part == 'sends' &&
          (failed != null || stayed > 0)) {
        stayed++;
        continue;
      }
      final moved = _undoMoves(key);
      if (!sameSetting(now, value.after) ||
          // Linked or taken apart since, so it would move another channel.
          moved != null &&
              value.moved != null &&
              !listEquals(moved, value.moved)) {
        stayed++;
        continue;
      }
      final ch = key.ch;
      final error = ch == null
          ? await _takeBackMaster(key, value.before)
          : await _putBack(ch, key, value.before, now: now);
      if (run != _undoRun) return null;
      failed ??= error;
    }
    if (failed != null) {
      // The next Undo is for this one again, not for an older change.
      if (_undoLater.contains(failed)) {
        _undoSteps.insert(math.min(place, _undoSteps.length), step);
        _dropClosedUndo();
      }
      return 'Not undone: $name. ${failed.replaceFirst(RegExp(r'\.$'), '')}.';
    }
    if (stayed == 0) {
      return step.stays == null ? null : 'Undone except ${step.stays}.';
    }
    return stayed == step.values.length
        ? 'Not undone: $name was changed since.'
        : 'Undone except $stayed of ${step.values.length}, changed since.';
  }

  Future<String?> _putBack(
    int ch,
    _UndoKey key,
    Object before, {
    required Object? now,
  }) async {
    final group = _undoGroup(key);
    if (group == null && key.field != _ownIcon) {
      return (await applySetting(ch, key.field, before)).error;
    }
    final target = captureNameTarget(ch);
    if (target == null || target.channel != ch) return 'Not possible now';
    _undoingKey = key;
    try {
      if (group != null) {
        final result = await assignChannel(
          target,
          key.field,
          before as bool,
          expected: now as bool,
        );
        return result.error;
      }
      final result = await iconChannel(target, before as ChannelIconSelection);
      return result.saved ? null : result.message;
    } finally {
      _undoingKey = null;
    }
  }

  Future<String?> _takeBackMaster(_UndoKey key, Object value) async {
    final output = key.output;
    final context = _captureOutputEdit(output, 'master');
    final policy = engine.clientPolicy;
    if (context == null ||
        context.target != output ||
        !_undoMasterOpen(output, fader: key.field == 'fader') ||
        key.field == 'fader' &&
            policy != null &&
            !_ownMix(output) &&
            !policy.allowsFader(value)) {
      return 'Limited on this device';
    }
    final relationship = context.relationship;
    final group = _outputIndex(output, 'subgroup');
    final bus = _outputIndex(output, 'bus');
    final String command;
    if (value is bool) {
      command = group != null
          ? Cmds.subgroupMute(group, value, relationship: relationship)
          : bus != null
          ? Cmds.busMute(bus, value, relationship: relationship)
          : Cmds.mainMute(value);
    } else {
      final level = (value as num).toDouble();
      command = group != null
          ? Cmds.subgroupFader(group, level, relationship: relationship)
          : bus != null
          ? Cmds.busFader(bus, level, relationship: relationship)
          : Cmds.mainFader(level);
    }
    try {
      await _command(_clientId, command);
    } catch (error) {
      return plainError(error);
    }
    // The mixer says when it is there, and moves the fader with it.
    final run = _undoRun, until = _nowMs() + ps.confirmTimeoutMs;
    while (run == _undoRun && !sameSetting(_undoValue(key), value)) {
      if (_nowMs() >= until) return 'Not confirmed';
      await Future<void>.delayed(const Duration(milliseconds: 80));
    }
    return null;
  }

  @override
  void _clearUndo() {
    _undoRun++;
    _openChanges.clear();
    _undoSteps.clear();
    _undoName.value = null;
    _answerUndo();
  }
}
