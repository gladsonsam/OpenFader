part of 'app_store.dart';

typedef _FixBand = ({int band, double gain, double hz, EqFilterShape? shape});

/// Suggestions of a take check on channels that need not be open. Each value
/// goes the way of a shared setting, so the mixer confirms one after the other.
mixin _AppStoreChannelFix on _AppStoreContext, _AppStoreSharedSettings
    implements ChannelFixStore {
  @override
  List<int> _fixChannels = const [];

  @override
  void readForFixes(List<int> channels) {
    if (listEquals(channels, _fixChannels)) return;
    _fixChannels = List.of(channels);
    if (engine.connected) cmdFocus();
  }

  double? _fixNumber(int ch, String field) => switch (settingOf(ch, field)) {
    final num value => value.toDouble(),
    _ => null,
  };

  List<double>? _fixRange(int ch, String field) =>
      parameterRange(_settingPresentation(ch, field));

  /// The nearest value the mixer can hold.
  double _fixStep(int ch, String field, double value,
      [Map<String, dynamic>? shown]) {
    shown ??= _settingPresentation(ch, field);
    final range = parameterRange(shown);
    final wanted = range == null ? value : value.clamp(range.first, range.last);
    final choices = parameterChoices(shown);
    if (choices.isNotEmpty) {
      return choices
          .map((choice) => choice.value)
          .reduce((a, b) => (a - wanted).abs() <= (b - wanted).abs() ? a : b);
    }
    final step =
        ParameterGrid.fromMetadata(shown)?.snap(wanted) ??
        parameterDetent(shown, wanted) ??
        parameterStep(shown)?.snap(wanted) ??
        wanted;
    final native = mixerProviderPolicy(engine.driver)
        .quantizeParameter(field, step);
    return native is num ? native.toDouble() : step;
  }

  static const _fixOtherSession =
      'The mixer was connected again. Check this channel there.';

  /// A mixer that does not tell its steps still rounds.
  bool _fixTook(String field, Object? now, Object wanted) =>
      sameSetting(now, wanted) ||
      now is num &&
          wanted is num &&
          (now - wanted).abs() <=
              (field.endsWith('_gain') ? .5 : .05 * wanted.abs());

  /// An access rule or a lock, which reading does not change.
  String? _fixRefused(int ch, String field) {
    final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    if (!engine.connected || !engine.capsReady || key == null) {
      return 'Connect the mixer to set this.';
    }
    final holder = engine.locks[ch];
    if (holder != null && holder != engine.clientId) {
      return 'This channel is locked by another device.';
    }
    return accessTargetAllowed(key) && _accessParamAllowed(ch, field)
        ? null
        : 'This device may not change this channel.';
  }

  @override
  FixView fixView(int channel, List<CheckFilter> filters) {
    final values = <FixValue>[];
    for (final filter in filters) {
      final view = switch (filter.bell) {
        null => _lowCutFix(channel, filter.hz),
        final bell => _bellFix(channel, filter.hz, bell.db, bell.q),
      };
      switch (view) {
        case FixIsSet():
          continue;
        case FixReady(values: final more):
          values.addAll(more);
        case FixWaits() || FixBlocked():
          return view;
      }
    }
    return values.isEmpty ? const FixIsSet() : FixReady(values);
  }

  FixView _lowCutFix(int ch, double hz) {
    if (_fixRefused(ch, 'hpf_freq') case final reason?) {
      return FixBlocked(reason);
    }
    if (!_stripParamApplies(ch, 'hpf_freq')) {
      return const FixBlocked('This channel has no low cut.');
    }
    final switched = _stripParamApplies(ch, 'hpf_on');
    final now = _fixNumber(ch, 'hpf_freq');
    final on = switched ? settingOf(ch, 'hpf_on') : true;
    if (now == null ||
        on is! bool ||
        _stageMissing(ch, 'hpf_freq') ||
        switched && _stageMissing(ch, 'hpf_on')) {
      return const FixWaits();
    }
    // A little lower does nearly the same.
    if (on && now >= hz * .85) return const FixIsSet();
    final range = _fixRange(ch, 'hpf_freq');
    if (range == null) return const FixWaits();
    if (hz < range.first || hz > range.last) {
      return const FixBlocked('This low cut does not reach that far.');
    }
    return FixReady([
      (field: 'hpf_freq', value: _fixStep(ch, 'hpf_freq', hz)),
      if (!on) (field: 'hpf_on', value: true),
    ]);
  }

  static double _octaves(double a, double b) =>
      (math.log(a / b) / math.ln2).abs();

  int _fixBandCount(int ch) {
    final policy = mixerProviderPolicy(engine.driver);
    final leaf = policy.eqBandCountLeaf;
    return policy.eqBandCount(
      leaf != null && _stripParamApplies(ch, leaf)
          ? _fixNumber(ch, leaf)
          : null,
      _stripParamApplies(ch, 'eq6_gain'),
    );
  }

  /// The EQ bands of a channel, or null while they are read.
  List<_FixBand>? _fixBands(int ch, int count) {
    final policy = mixerProviderPolicy(engine.driver);
    final bands = <_FixBand>[];
    for (var band = 1; band <= count; band++) {
      if (!_stripParamApplies(ch, 'eq${band}_gain') ||
          !_stripParamApplies(ch, 'eq${band}_freq')) {
        continue;
      }
      final gain = _fixNumber(ch, 'eq${band}_gain');
      final hz = _fixNumber(ch, 'eq${band}_freq');
      final typed = _stripParamApplies(ch, 'eq${band}_type');
      final type = typed ? _fixNumber(ch, 'eq${band}_type')?.toInt() : null;
      if (gain == null || hz == null || typed && type == null) return null;
      bands.add((
        band: band,
        gain: gain,
        hz: hz,
        shape: EqFilterShape.fromValue(policy.eqPresentationType(type)),
      ));
    }
    return bands;
  }

  FixView _bellFix(int ch, double hz, double db, double q) {
    if (_fixRefused(ch, 'eq1_gain') case final reason?) {
      return FixBlocked(reason);
    }
    final count = _fixBandCount(ch);
    final switched = _stripParamApplies(ch, 'eq_on');
    final on = switched ? settingOf(ch, 'eq_on') : true;
    if (on is! bool) return const FixWaits();
    double octaves(double f) => _octaves(f, hz);
    final bands = _fixBands(ch, count);
    if (bands == null) return const FixWaits();
    final free = <({int band, double away})>[];
    ({int band, double gain})? there;
    var bells = 0, used = false;
    for (final (:band, :gain, hz: f, :shape) in bands) {
      if (gain.abs() > .25) used = true;
      if (shape != EqFilterShape.bell) continue;
      final range = _fixRange(ch, 'eq${band}_freq');
      if (range == null || hz < range.first || hz > range.last) continue;
      bells++;
      final away = octaves(f);
      if (gain.abs() <= .25) {
        free.add((band: band, away: away));
      } else if (away < 1 / 6 && gain * db > 0) {
        there = (band: band, gain: gain);
      }
    }
    if (there != null && on && there.gain.abs() >= db.abs() * .6) {
      return const FixIsSet();
    }
    if (bells == 0) {
      return const FixBlocked('No EQ band of this channel fits.');
    }
    if (!on && used) {
      return const FixBlocked(
        'The EQ is off and has other settings. Open the channel to decide.',
      );
    }
    free.sort((a, b) => a.away.compareTo(b.away));
    final band = there?.band ?? free.firstOrNull?.band;
    if (band == null) {
      return const FixBlocked('All EQ bands are in use. Open the channel.');
    }
    final width = _stripParamApplies(ch, 'eq${band}_q');
    if (_fixRange(ch, 'eq${band}_gain') == null ||
        width && _fixNumber(ch, 'eq${band}_q') == null) {
      return const FixWaits();
    }
    final bandSwitched = _stripParamApplies(ch, 'eq${band}_on');
    final bandOn = bandSwitched ? settingOf(ch, 'eq${band}_on') : true;
    if (bandOn is! bool) return const FixWaits();
    return FixReady([
      (field: 'eq${band}_freq', value: _fixStep(ch, 'eq${band}_freq', hz)),
      if (width) (field: 'eq${band}_q', value: _fixStep(ch, 'eq${band}_q', q)),
      // Last, so that nothing is cut on the way.
      (field: 'eq${band}_gain', value: _fixStep(ch, 'eq${band}_gain', db)),
      if (!bandOn) (field: 'eq${band}_on', value: true),
      if (!on) (field: 'eq_on', value: true),
    ]);
  }

  /// What the mixer has, as soon as it told.
  Future<Object?> _fixRead(int ch, String field, int session) async {
    for (
      var tries = 0;
      tries < 60 && engine.session == session && settingOf(ch, field) == null;
      tries++
    ) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    return engine.session == session ? settingOf(ch, field) : null;
  }

  @override
  FixView? gainFix(int channel, double lowerBy) {
    final state = _activePreampStateFor(channel);
    if (!_stripParamApplies(channel, 'gain') ||
        state?['gain_available'] == false ||
        _settingPresentation(channel, 'gain')?['hidden'] == true ||
        engine.parameterMetadata['gain']?['unit'] != 'dB') {
      return null;
    }
    if (_fixRefused(channel, 'gain') case final reason?) {
      return FixBlocked(reason);
    }
    const shared = FixBlocked(
      'Another channel uses this gain. Open the channel to decide.',
    );
    final now = _fixNumber(channel, 'gain');
    if (mixerProviderPolicy(engine.driver).preampStateLeaf != null) {
      final head = preampScopeFor(channel);
      if (head == null || !head.editable || head.gain == null) {
        return const FixWaits();
      }
      if (!head.gainIndependent) return shared;
    } else if (_gainShared(channel)) {
      return shared;
    }
    if (now == null) return const FixWaits();
    final range = preampGainRangeFor(channel);
    final wanted = range == null
        ? now - lowerBy
        : (now - lowerBy).clamp(range.first, range.last);
    final value = _fixStep(channel, 'gain', wanted);
    return now - value < math.min(1, lowerBy)
        ? const FixBlocked('The gain is at its lowest. Turn the source down.')
        : FixReady([(field: 'gain', value: value)]);
  }

  /// Whether a second channel has the same input.
  bool _gainShared(int ch) {
    for (final field in const ['source', 'source_a']) {
      if (!engine.supportedParams.contains(field)) continue;
      final own = _maps.confirmed[ch]?[field];
      if (own == null) continue;
      if (engine.strips.any(
        (strip) =>
            strip.ch != ch && _maps.confirmed[strip.ch]?[field] == own,
      )) {
        return true;
      }
    }
    return false;
  }

  @override
  FixView unmuteFix(int channel) {
    if (_fixRefused(channel, 'mute') case final reason?) {
      return FixBlocked(reason);
    }
    if (controlGroupNoteOf(channel).value.mutedBy case final by?) {
      return FixBlocked(by);
    }
    return switch (settingOf(channel, 'mute')) {
      true => const FixReady([(field: 'mute', value: false)]),
      false => const FixIsSet(),
      _ => const FixWaits(),
    };
  }

  @override
  Future<({FixReceipt? receipt, String? error})> applyFix(
    int channel,
    List<FixValue> values,
  ) async {
    final session = engine.session;
    final done = <({String field, Object before, Object after})>[];
    for (final (:field, :value) in values) {
      if (engine.session != session) {
        return (receipt: null, error: _fixOtherSession);
      }
      // A value set just before can make the mixer send this one again.
      final read = await _fixRead(channel, field, session);
      if (engine.session != session) {
        return (receipt: null, error: _fixOtherSession);
      }
      final result = await applySetting(channel, field, value);
      if (engine.session != session) {
        return (receipt: null, error: _fixOtherSession);
      }
      // Without an error it tells what was there when it was sent, and nothing
      // where somebody else had set the same.
      final before = result.error == null ? result.before : read;
      final now = settingOf(channel, field);
      // Only a value that was sent can have been rounded. Any other is from
      // somebody else, and stays.
      final took =
          result.error == null ||
          result.error == settingNotConfirmed && _fixTook(field, now, value);
      if (took && before != null && now != null && !sameSetting(now, before)) {
        done.add((field: field, before: before, after: now));
      }
      if (result.error case final error? when !took) {
        final undone = await undoFix((
          session: session,
          channel: channel,
          values: done,
        ));
        return (
          receipt: undone.left,
          error:
              undone.error == null &&
                  sameSetting(settingOf(channel, field), read)
              ? '$error. Nothing was changed.'
              : '$error. Check this channel on the mixer.',
        );
      }
    }
    return (
      receipt: (session: session, channel: channel, values: done),
      error: null,
    );
  }

  @override
  Future<({String? error, FixReceipt? left})> undoFix(
    FixReceipt receipt,
  ) async {
    String? problem;
    final left = <({String field, Object before, Object after})>[];
    for (final (:field, :before, :after) in receipt.values.reversed) {
      // What is read again right now is not a change of somebody else.
      final now = await _fixRead(receipt.channel, field, receipt.session);
      // Another mixer can have come while the last value was confirmed.
      if (engine.session != receipt.session) {
        return (error: _fixOtherSession, left: null);
      }
      if (now == null) {
        problem = 'Not read';
        left.insert(0, (field: field, before: before, after: after));
        continue;
      }
      if (sameSetting(now, before)) continue;
      if (!sameSetting(now, after)) {
        problem = 'Changed since, so it stays';
        continue;
      }
      final result = await applySetting(receipt.channel, field, before);
      if (result.error case final error?) {
        problem = error;
        left.insert(0, (field: field, before: before, after: after));
      }
    }
    if (engine.session != receipt.session) {
      return (error: _fixOtherSession, left: null);
    }
    return (
      error: problem,
      left: left.isEmpty
          ? null
          : (session: receipt.session, channel: receipt.channel, values: left),
    );
  }
}
