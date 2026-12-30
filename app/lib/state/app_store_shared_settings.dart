part of 'app_store.dart';

/// A setting of the open channel that was changed here and came to rest.
typedef SettledSetting = ({
  int channel,
  String field,
  Object before,
  Object value,
});

/// Sent, and the mixer did not tell the same value in time.
const settingNotConfirmed = 'Not confirmed';

/// The mixer rounds a value to its own steps.
bool sameSetting(Object? a, Object? b) =>
    a is num && b is num ? (a - b).abs() <= .001 + .002 * b.abs() : a == b;

abstract interface class _AppStoreSharedSettingsContract {
  List<int> get _settingChannels;
  List<int> get _fixChannels;
  _SettingEdit? get _settingEdit;
  Object? settingOf(int channel, String field);
  Future<({String? error, Object? before})> applySetting(
    int channel,
    String field,
    Object value,
  );
  void _noteSettingWrite(Map command);
  void _pollSettings(double now);
  void _interruptSetting(String error);
}

/// Several channels that share what is changed on the open one. The open
/// channel is written the usual way. Once the mixer has confirmed a value, the
/// owner of the list puts it on the others, one captured channel at a time.
mixin _AppStoreSharedSettings on _AppStoreContext {
  static const _restMs = 500.0, _readMs = 6000.0;

  @override
  List<int> _settingChannels = const [];
  ValueChanged<SettledSetting>? _onSettled;
  final _writes = <(int, String), ({Object before, double at})>{};
  @override
  _SettingEdit? _settingEdit;

  /// Follows changes on [channels]. They are read before the other ones.
  void shareSettings(
    List<int> channels,
    ValueChanged<SettledSetting>? onSettled,
  ) {
    if (onSettled != null && listEquals(channels, _settingChannels)) return;
    _settingChannels = onSettled == null ? const [] : List.of(channels);
    _onSettled = onSettled;
    if (onSettled == null) _writes.clear();
    if (engine.connected) cmdFocus();
  }

  /// What belongs to one channel only, or has a key of its own: its name, its
  /// source and preamp, its link, and level, mute and solo.
  bool _sharedSetting(String field) =>
      !const {
        'name', 'color', 'icon', 'link', 'fader', 'mute', 'solo', //
        'gain', 'phantom',
      }.contains(field) &&
      !field.startsWith('source') &&
      field != _providerLeaf(engine, 'source_select') &&
      field != _providerLeaf(engine, 'provider:source_mode') &&
      _inputStageLeaf(field) == null;

  @override
  void _noteSettingWrite(Map command) {
    if (_onSettled == null ||
        command['cmd'] != 'param' && command['cmd'] != 'param_guarded') {
      return;
    }
    final ch = command['ch'], field = command['field'];
    if (ch is! int || field is! String || !_settingChannels.contains(ch)) {
      return;
    }
    final edit = _settingEdit;
    if (edit != null && edit.target.channel == ch && edit.field == field) {
      return;
    }
    final expect = command['expect'];
    final others = expect is Map ? expect['coedit'] : null;
    for (final id in {
      field,
      if (others is String) ...(jsonDecode(others) as Map).keys.cast<String>(),
    }) {
      final before = _writes[(ch, id)]?.before ?? _maps.confirmed[ch]?[id];
      if (before == null || !_sharedSetting(id)) continue;
      _writes[(ch, id)] = (before: before, at: _nowMs());
    }
  }

  /// The value the mixer confirmed, or null.
  @override
  Object? settingOf(int channel, String field) =>
      engine.valueCurrent(channel, field)
      ? (_maps.confirmed[channel]?[field])
      : null;

  /// Puts one confirmed value on another channel and waits for the mixer.
  /// [before] is what it replaced, and null where nothing changed.
  @override
  Future<({String? error, Object? before})> applySetting(
    int channel,
    String field,
    Object value,
  ) {
    final target = captureNameTarget(channel);
    if (_settingEdit != null || target == null || target.channel != channel) {
      return Future.value((error: 'Not possible now', before: null));
    }
    final edit = _settingEdit = _SettingEdit(
      target,
      field,
      value,
      _nowMs() + _readMs,
    );
    _advanceSetting(_nowMs());
    return edit.done.future;
  }

  @override
  void _interruptSetting(String error) => _finishSetting(error);

  void _finishSetting(String? error) {
    final edit = _settingEdit;
    if (edit == null) return;
    _settingEdit = null;
    edit.done.complete((
      error: error,
      before: edit.sent && error == null ? edit.before : null,
    ));
  }

  Map<String, dynamic>? _settingPresentation(int ch, String field) =>
      parameterPresentation(engine.parameterMetadata[field], (id) {
        final value = settingOf(ch, id);
        return value is num ? value.toDouble() : null;
      }, stripKind: _presetFamily(ch)?['kind'] as String?);

  /// Why this channel can never take the value, or null.
  String? _settingRefused(_SettingEdit edit) {
    final target = edit.target, field = edit.field, ch = target.channel;
    if (!engine.connected ||
        engine.session != target.session ||
        target.accessEpoch != controlAccessEpoch ||
        !engine.strips.any((s) => s.ch == ch && s.key == target.key)) {
      return 'The mixer changed';
    }
    if (!_stripParamApplies(ch, field) ||
        _canonicalParamChannel(ch, field) != ch) {
      return 'Not on this channel';
    }
    final holder = engine.locks[ch];
    if (holder != null && holder != engine.clientId) return 'Channel locked';
    if (!accessTargetAllowed(target.key) || !_accessParamAllowed(ch, field)) {
      return 'Limited on this device';
    }
    final policy = engine.clientPolicy;
    if (field == 'fader' &&
        policy != null &&
        (!policy.allowMainFaders || !policy.allowsFader(edit.value))) {
      return 'Limited on this device';
    }
    final now = settingOf(ch, field);
    if (now == null) return null;
    final value = edit.value;
    if ((now is bool) != (value is bool) || (now is num) != (value is num)) {
      return 'Not on this channel';
    }
    final shown = _settingPresentation(ch, field);
    if (shown?['hidden'] == true) return 'Not on this channel';
    if (value is num) {
      final range = parameterRange(shown);
      final choices = parameterChoices(shown);
      if (range != null && (value < range.first || value > range.last) ||
          choices.isNotEmpty &&
              !choices.any((c) => (c.value - value).abs() < .0001)) {
        return 'Out of range';
      }
    }
    return null;
  }

  bool _sendLevel(int ch, String field) =>
      _MixSend.levelPattern.hasMatch(field) || _sendProfile(ch, field) != null;

  /// Whether the field has a guarded way of its own.
  bool _ownWay(int ch, String field) =>
      field == 'fader' || field == 'mute' || _sendLevel(ch, field);

  /// Whether the channel is still being read or changed.
  bool _settingWaits(int ch, String field) {
    final linked = _linkedEditFields(field);
    return settingOf(ch, field) == null ||
        ps.isPending(_maps, ch, field) ||
        ps.isPending(_maps, ch, 'link') ||
        _presetEditingBlocked(ch, field) ||
        _settingPresentation(ch, field)?['available'] == false ||
        linked != null && _linkedEdit(ch, field, linked) == null ||
        _stageMissing(ch, field) ||
        field.startsWith('send') && _inputScope(ch, field) == null ||
        _ownWay(ch, field) && _nativeInputReady(ch, field) == false;
  }

  /// Some mixers want to know what a preamp or low cut was for this write.
  bool _stageMissing(int ch, String field) {
    final stage = _inputStageLeaf(field);
    return stage != null && _inputStage(ch, field, stage) == null;
  }

  void _advanceSetting(double now) {
    final edit = _settingEdit;
    if (edit == null) return;
    final ch = edit.target.channel, field = edit.field;
    final confirmed = settingOf(ch, field);
    if (edit.sent) {
      if (sameSetting(confirmed, edit.value) &&
          !ps.isPending(_maps, ch, field)) {
        _finishSetting(null);
      } else if (now >= edit.deadline) {
        _finishSetting(settingNotConfirmed);
      }
      return;
    }
    final refused = _settingRefused(edit);
    if (refused != null) return _finishSetting(refused);
    if (_settingWaits(ch, field)) {
      if (now >= edit.deadline) _finishSetting('Not read');
      return;
    }
    if (sameSetting(confirmed, edit.value)) return _finishSetting(null);
    edit
      ..sent = true
      ..before = confirmed
      ..deadline = now + ps.confirmTimeoutMs;
    _writeSetting(edit, confirmed!);
  }

  void _writeSetting(_SettingEdit edit, Object confirmed) {
    final ch = edit.target.channel, field = edit.field, value = edit.value;
    final context = _paramOutputContext(ch, field);
    // These have their own guarded ways, for the channel they are given.
    if (_ownWay(ch, field) && _writeNativeInput(ch, field, value) ||
        _queueScopedSend(ch, field, value)) {
      return;
    }
    final linked = _linkedEditFields(field);
    final stage = _inputStageLeaf(field);
    final Map<String, Object> expected;
    if (stage != null) {
      final scope = _inputStage(ch, field, stage);
      if (scope == null) return _finishSetting('Changed since');
      expected = {stage: scope.guard, field: scope.observed};
    } else if (field == 'gain') {
      // Its preamp, as far as the mixer tells which one that is.
      expected = _preampExpect(ch);
      if (mixerProviderPolicy(engine.driver).preampStateLeaf != null) {
        final head = preampScopeFor(ch);
        if (head == null || !head.gainIndependent || !head.editable) {
          return _finishSetting('Changed since');
        }
        expected[field] = head.gain!;
      }
    } else if (linked != null) {
      final guard = _linkedEdit(ch, field, linked);
      if (guard == null) return _finishSetting('Changed since');
      expected = guard.expected;
    } else {
      final group = field.startsWith('automix_')
          ? settingOf(ch, 'automix_group')
          : null;
      expected = {'automix_group': ?group};
    }
    unawaited(
      _command(
        _clientId,
        expected.isEmpty
            ? switch (value) {
                num() when field == 'fader' => Cmds.fader(
                  ch,
                  value.toDouble(),
                  null,
                  context?.relationship,
                ),
                bool() when field == 'mute' => Cmds.mute(
                  ch,
                  value,
                  null,
                  context?.relationship,
                ),
                _ => Cmds.param(
                  ch,
                  field,
                  value,
                  relationship: context?.relationship,
                ),
              }
            : Cmds.paramGuarded(
                ch,
                field,
                value,
                expected,
                relationship: context?.relationship,
              ),
      ).catchError((Object error) {
        if (identical(_settingEdit, edit)) _finishSetting(plainError(error));
      }),
    );
  }

  @override
  void _pollSettings(double now) {
    _advanceSetting(now);
    for (final MapEntry(key: (ch, field), value: write)
        in _writes.entries.toList()) {
      if (ps.isPending(_maps, ch, field)) {
        _writes[(ch, field)] = (before: write.before, at: now);
        continue;
      }
      if (now - write.at < _restMs) continue;
      final value = settingOf(ch, field);
      if (value != null && !sameSetting(value, write.before)) {
        _writes.remove((ch, field));
        _onSettled?.call((
          channel: ch,
          field: field,
          before: write.before,
          value: value,
        ));
      } else if (now - write.at >= ps.confirmTimeoutMs) {
        _writes.remove((ch, field));
      }
    }
  }
}

class _SettingEdit {
  final ChannelNameTarget target;
  final String field;
  final Object value;
  double deadline;
  bool sent = false;
  Object? before;
  final done = Completer<({String? error, Object? before})>();
  _SettingEdit(this.target, this.field, this.value, this.deadline);
}
