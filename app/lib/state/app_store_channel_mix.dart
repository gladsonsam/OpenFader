part of 'app_store.dart';

/// One part of a mix for one channel while it is worked out.
class _MixDraft {
  _MixDraft(this.target);
  final MixTarget target;
  int get ch => target.channel;

  /// What the channel has once this part is set. The range and the choices of
  /// a value can depend on another one.
  final after = <String, Object>{};
  final values = <FixValue>[];
  final words = <String>[], notes = <String>[];
  bool waits = false, lowers = false;

  /// Puts the values in the order of their [rank]. The rest stays as it is.
  void order(int Function(FixValue value) rank) {
    final ranks = {for (final value in values) value: rank(value)};
    final steps = ranks.values.toSet().toList()..sort();
    final sorted = [
      for (final step in steps)
        for (final value in values)
          if (ranks[value] == step) value,
    ];
    values
      ..clear()
      ..addAll(sorted);
  }
}

/// Turns the mix of a take into values that the channels of this mixer have.
/// What a channel cannot do is told. They are set as suggestions are.
mixin _AppStoreChannelMix
    on
        _AppStoreContext,
        _AppStoreAccess,
        _AppStoreChannelFix,
        _AppStoreLiveHelp
    implements ChannelMixStore {
  static const _shelfQ = .7;

  /// How far an open fader goes up in one go, from where a channel counts for
  /// the loudness, as in live help, and from where it can be heard at all.
  static const _mostUp = 6.0, _openFrom = -30.0, _heardFrom = -60.0;
  static const _unknownLevel =
      'not set, as the mixer does not tell where it records this track.';

  @override
  int? get fixSession =>
      engine.connected && engine.capsReady ? engine.session : null;

  @override
  String channelName(int channel) {
    final strip = engine.strips.where((s) => s.ch == channel).firstOrNull;
    return strip == null ? 'Channel ${channel + 1}' : engine.stripName(strip);
  }

  @override
  List<int> linkedChannels(int channel) => [
    for (final ch in _linkedStrips(channel))
      if (ch != channel) ch,
  ];

  @override
  MixPartView mixPart(MixTarget target, MixPart part, {double? fader}) {
    final draft = _MixDraft(target);
    final field = switch (part) {
      MixPart.eq => _eqLeaf(draft.ch),
      MixPart.gate => 'gate_on',
      MixPart.comp => 'comp_on',
      MixPart.pan => 'pan',
      _ => 'fader',
    };
    if (_fixRefused(draft.ch, field) case final reason?) {
      return MixPartView(notes: [reason]);
    }
    switch (part) {
      case MixPart.eq:
        _mixLowCut(draft);
        _mixEq(draft);
        _orderEq(draft);
      case MixPart.gate:
        _mixGate(draft);
      case MixPart.comp:
        _mixComp(draft);
        _orderComp(draft);
      case MixPart.effects:
        _mixEffect(draft, EffectSound.reverb, target.mix.reverb);
        _mixEffect(draft, EffectSound.delay, target.mix.delay);
      case MixPart.pan:
        _mixPan(draft);
      case MixPart.level:
        _mixLevel(draft, fader);
    }
    return MixPartView(
      values: draft.values,
      words: draft.words,
      notes: draft.notes,
      waits: draft.waits,
      lowers: draft.lowers,
    );
  }

  Map<String, dynamic>? _mixShown(_MixDraft d, String field) =>
      parameterPresentation(engine.parameterMetadata[field], (id) {
        final value = d.after[id] ?? settingOf(d.ch, id);
        return value is num ? value.toDouble() : null;
      }, stripKind: _presetFamily(d.ch)?['kind'] as String?);

  bool _mixHas(_MixDraft d, String field) =>
      _stripParamApplies(d.ch, field) && _mixShown(d, field)?['hidden'] != true;

  /// Plans one value. False where the channel has no such setting.
  bool _mixPut(_MixDraft d, String field, Object value) {
    if (!_mixHas(d, field)) return false;
    final now = settingOf(d.ch, field);
    if (now == null || _stageMissing(d.ch, field)) {
      d.waits = true;
      return true;
    }
    if ((now is bool) != (value is bool)) return false;
    d.after[field] = value;
    if (!sameSetting(now, value)) d.values.add((field: field, value: value));
    return true;
  }

  /// Plans the nearest value the mixer can hold, and gives it back. It tells
  /// where that is further away than [near], or than a part of the value.
  double? _mixNumber(
    _MixDraft d,
    String field,
    double wanted,
    String name,
    String Function(double value) words, {
    double near = .5,
  }) {
    if (!_mixHas(d, field)) {
      d.notes.add('$name ${words(wanted)}: this channel has no such setting.');
      return null;
    }
    final value = _fixStep(d.ch, field, wanted, _mixShown(d, field));
    if (!_mixPut(d, field, value)) return null;
    if ((value - wanted).abs() > math.max(near, wanted.abs() * .15)) {
      d.notes.add(
        '$name ${words(wanted)}: the nearest here is ${words(value)}.',
      );
    }
    return value;
  }

  void _mixLowCut(_MixDraft d) {
    final cuts = [
      for (final filter in d.target.mix.filters)
        if (filter.shape == EqFilterShape.lowCut) filter.hz,
    ];
    final switched = _mixHas(d, 'hpf_on');
    if (!_mixHas(d, 'hpf_freq')) {
      if (cuts.isNotEmpty) {
        d.notes.add('Low cut ${checkHz(cuts.first)}: this channel has none.');
      }
      return;
    }
    final before = d.values.length;
    if (cuts.isEmpty) {
      if (switched) {
        _mixPut(d, 'hpf_on', false);
      } else if (parameterRange(_mixShown(d, 'hpf_freq')) case final range?) {
        // Without a switch it is off at its lowest.
        _mixPut(d, 'hpf_freq', range.first);
      }
      if (d.values.length > before) d.words.add('Low cut off');
      return;
    }
    final hz = _mixNumber(
      d, 'hpf_freq', cuts.reduce(math.max), 'Low cut', checkHz, //
    );
    if (switched) _mixPut(d, 'hpf_on', true);
    if (hz != null) d.words.add('Low cut ${checkHz(hz)}');
  }

  /// Whether another model of the processor is loaded, whose settings cannot
  /// be told apart from those that are meant.
  bool _mixOtherModel(_MixDraft d, ProcessorPresetKind kind, String name) {
    for (final field in mixerProviderPolicy(
      engine.driver,
    ).presetModelFields(kind)) {
      if (!_stripParamApplies(d.ch, field)) continue;
      final model = _fixNumber(d.ch, field);
      if (model == null) {
        d.waits = true;
      } else if (model != 0) {
        d.notes.add('$name: not set, as another model is loaded here.');
        return true;
      }
    }
    return false;
  }

  /// The native type that makes a band this shape. Null where that is not
  /// possible, and no type where the band has the shape already.
  ({double? type})? _mixShape(
    _MixDraft d,
    int band,
    int last,
    EqFilterShape? now,
    EqFilterShape shape,
  ) {
    if (now == shape) return (type: null);
    final policy = mixerProviderPolicy(engine.driver);
    final field = 'eq${band}_type';
    if (!_mixHas(d, field) ||
        policy.presetFieldFixed(
          field, _presetFamily(d.ch)?['kind'] as String?, //
        )) {
      return null;
    }
    final choices = parameterChoices(_mixShown(d, field));
    if (choices.isNotEmpty && policy.useNativeEqChoices) {
      return choices
          .where(
            (choice) =>
                policy.eqPresentationType(choice.value.toInt()) == shape.value,
          )
          .map((choice) => (type: choice.value as double?))
          .firstOrNull;
    }
    // Without choices the outer bands are a shelf or a bell.
    final outer = band == 1
        ? EqFilterShape.lowShelf
        : band == last
        ? EqFilterShape.highShelf
        : null;
    return outer != null && (shape == outer || shape == EqFilterShape.bell)
        ? (type: policy.eqNativeType(shape).toDouble())
        : null;
  }

  void _mixEq(_MixDraft d) {
    final filters = [
      for (final filter in d.target.mix.filters)
        if (filter.shape != EqFilterShape.lowCut) filter,
    ]..sort((a, b) => b.db.abs().compareTo(a.db.abs()));
    void none(MixFilter filter, String why) =>
        d.notes.add('${filter.words}: $why');
    if (_mixOtherModel(d, ProcessorPresetKind.eq, 'EQ')) return;
    final policy = mixerProviderPolicy(engine.driver);
    final last = _fixBandCount(d.ch);
    final bands = _fixBands(d.ch, last);
    if (bands == null) {
      d.waits = true;
      return;
    }
    if (bands.isEmpty) {
      for (final filter in filters) {
        none(filter, 'this channel has no EQ.');
      }
      return;
    }

    // A band for each filter: first one with that shape, then the nearest. A
    // filter can push another one to its next choice, so that most of them fit.
    List<_FixBand> fitting(MixFilter filter) {
      double cost(_FixBand band) =>
          (band.shape == filter.shape ? 0 : 100) +
          _AppStoreChannelFix._octaves(band.hz, filter.hz);
      return [
        for (final band in bands)
          if (_fixRange(d.ch, 'eq${band.band}_freq') case final range?
              when filter.hz >= range.first &&
                  filter.hz <= range.last &&
                  _mixShape(d, band.band, last, band.shape, filter.shape) !=
                      null)
            band,
      ]..sort((a, b) => cost(a).compareTo(cost(b)));
    }

    final taken = <int, MixFilter>{};
    bool place(MixFilter filter, Set<int> tried) {
      for (final band in fitting(filter)) {
        if (!tried.add(band.band)) continue;
        final other = taken[band.band];
        if (other == null || place(other, tried)) {
          taken[band.band] = filter;
          return true;
        }
      }
      return false;
    }

    for (final filter in filters) {
      if (!place(filter, {})) none(filter, 'no EQ band is left for it.');
    }
    var flattened = false;
    for (final band in bands) {
      final id = 'eq${band.band}';
      final filter = taken[band.band];
      final changes = d.values.length;
      if (filter == null) {
        // Left over from before. A cut works without a gain.
        final cuts =
            band.shape == EqFilterShape.lowCut ||
            band.shape == EqFilterShape.highCut;
        if (cuts) {
          final bell = _mixShape(
            d, band.band, last, band.shape, EqFilterShape.bell, //
          );
          if (bell?.type case final type?) {
            _mixPut(d, '${id}_type', type);
          } else if (!_mixPut(d, '${id}_on', false)) {
            d.notes.add('EQ band ${band.band} is a cut and stays.');
          }
        }
        _mixPut(d, '${id}_gain', _fixStep(d.ch, '${id}_gain', 0));
        flattened |= d.values.length > changes;
        continue;
      }
      final type = _mixShape(d, band.band, last, band.shape, filter.shape);
      if (type?.type case final type?) _mixPut(d, '${id}_type', type);
      final hz = _fixStep(d.ch, '${id}_freq', filter.hz);
      _mixPut(d, '${id}_freq', hz);
      double? q;
      // A shelf keeps the gentle slope it was heard with.
      final width =
          filter.q ?? (filter.shape == EqFilterShape.bell ? null : _shelfQ);
      if (width case final wanted?
          when _mixHas(d, '${id}_q') &&
              (filter.shape == EqFilterShape.bell || policy.shelfUsesQ)) {
        q = _fixStep(d.ch, '${id}_q', wanted, _mixShown(d, '${id}_q'));
        _mixPut(d, '${id}_q', q);
      }
      final db = _mixNumber(
        d, '${id}_gain', filter.db, 'EQ at ${checkHz(hz)}', mixDb, //
      );
      _mixPut(d, '${id}_on', true);
      d.words.add(
        MixFilter(filter.shape, hz, db: db ?? 0, q: q).words,
      );
    }
    if (flattened) d.words.add('Other bands flat');
    if (taken.isNotEmpty) _mixPut(d, 'eq_on', true);
  }

  /// Whether a planned number is below what the mixer has.
  bool _mixLess(_MixDraft d, FixValue value) =>
      switch ((value.value, settingOf(d.ch, value.field))) {
        (final num after, final num now) => after < now,
        _ => false,
      };

  static final _eqField = RegExp(r'^eq(\d+)_(\w+)$');

  /// What makes it quieter comes first and what makes it louder comes last. A
  /// boost is never moved to another place before it is as low as it gets.
  void _orderEq(_MixDraft d) {
    final cutting = !_mixHas(d, 'hpf_on') || settingOf(d.ch, 'hpf_on') == true;
    d.order((value) {
      final (:field, value: wanted) = value;
      if (field == 'hpf_on') return wanted == true ? 1 : 9;
      if (field == 'hpf_freq') return cutting && _mixLess(d, value) ? 9 : 0;
      final match = _eqField.firstMatch(field);
      if (match == null) return 8;
      final gain = 'eq${match[1]}_gain';
      final cut = switch (d.after[gain] ?? settingOf(d.ch, gain)) {
        final num db => db < 0,
        _ => false,
      };
      switch (match[2]) {
        case 'gain':
          if (!_mixLess(d, value)) return 7;
          // A band that is a cut now may not take a gain before its new type.
          final shown = _settingPresentation(d.ch, field);
          return shown?['hidden'] != true && shown?['available'] != false
              ? 2
              : cut
              ? 3
              : 5;
        case 'type':
          return cut ? 3 : 5;
        case 'on':
          return cut && wanted == true ? 4 : 8;
        default:
          return cut ? 4 : 6;
      }
    });
  }

  /// What the channel adds between the recorded signal and its dynamics. Null
  /// while that is read or where it is not known.
  double? _mixOffset(_MixDraft d) {
    final gains = d.target.gains;
    if (gains == null) return null;
    var offset = 0.0;
    for (final field in gains) {
      if (!_stripParamApplies(d.ch, field)) return null;
      final gain = _fixNumber(d.ch, field);
      if (gain == null) {
        d.waits = true;
        return null;
      }
      offset += gain;
    }
    return offset;
  }

  /// Gets a gate or compressor ready for its values. False where it stays.
  bool _mixPlain(_MixDraft d, ProcessorPresetKind kind, String name) {
    if (_mixOtherModel(d, kind, name)) return false;
    final plain = mixerProviderPolicy(engine.driver).plainProcessor(kind);
    if (plain == null) {
      d.notes.add('$name: not set, as its kind is not known here.');
      return false;
    }
    for (final MapEntry(:key, :value) in plain.entries) {
      _mixPut(d, key, value);
    }
    return true;
  }

  /// Turns a processor off that the mix does not have.
  void _mixOff(_MixDraft d, String field, String words) {
    _mixPut(d, field, false);
    if (d.values.isNotEmpty) d.words.add(words);
  }

  static String _ms(double value) => '${checkNumber(value)} ms';

  void _mixGate(_MixDraft d) {
    final gate = d.target.mix.gate;
    if (gate == null) return _mixOff(d, 'gate_on', 'Gate off');
    if (!_mixHas(d, 'gate_on') || !_mixHas(d, 'gate_thr')) {
      d.notes.add('Gate: this channel has none.');
      return;
    }
    final offset = _mixOffset(d);
    if (d.waits) return;
    if (offset == null) {
      d.notes.add('Gate: $_unknownLevel');
      return;
    }
    if (!_mixPlain(d, ProcessorPresetKind.gate, 'Gate')) return;
    final threshold = _mixNumber(
      d, 'gate_thr', gate.threshold + offset, 'Gate', checkDb, near: 1, //
    );
    final range = _mixNumber(
      d, 'gate_range', gate.range, 'Gate depth', checkDb, near: 1, //
    );
    _mixNumber(d, 'gate_att', gate.attack, 'Gate attack', _ms, near: 1);
    _mixNumber(d, 'gate_hold', gate.hold, 'Gate hold', _ms, near: 5);
    _mixNumber(d, 'gate_rel', gate.release, 'Gate release', _ms, near: 5);
    _mixPut(d, 'gate_on', true);
    d.words.add(
      'Gate at ${checkDb(threshold ?? 0)}'
      '${range == null ? '' : ', closes by ${checkDb(range)}'}',
    );
  }

  void _mixComp(_MixDraft d) {
    final comp = d.target.mix.comp;
    if (comp == null) return _mixOff(d, 'comp_on', 'Compressor off');
    if (!_mixHas(d, 'comp_on') || !_mixHas(d, 'comp_thr')) {
      d.notes.add('Compressor: this channel has none.');
      return;
    }
    final offset = _mixOffset(d);
    if (d.waits) return;
    if (offset == null) {
      d.notes.add('Compressor: $_unknownLevel');
      return;
    }
    if (!_mixPlain(d, ProcessorPresetKind.compressor, 'Compressor')) return;
    final threshold = _mixNumber(
      d, 'comp_thr', comp.threshold + offset, 'Compressor', checkDb, near: 1, //
    );
    final ratio = _mixNumber(
      d, 'comp_ratio', comp.ratio, 'Ratio', //
      (value) => '${checkNumber(value)}:1',
    );
    _mixNumber(d, 'comp_att', comp.attack, 'Attack', _ms, near: 1);
    _mixNumber(d, 'comp_rel', comp.release, 'Release', _ms, near: 5);
    final makeup = _mixNumber(d, 'comp_makeup', comp.makeup, 'Makeup', mixDb);
    _mixPut(d, 'comp_on', true);
    d.words.add(
      [
        'Compressor at ${checkDb(threshold ?? 0)}',
        if (ratio != null) '${checkNumber(ratio)}:1',
        if (makeup != null) 'makeup ${mixDb(makeup)}',
      ].join(', '),
    );
  }

  /// Quieter first, then on, and the makeup last where it goes up.
  void _orderComp(_MixDraft d) => d.order((value) {
    final less = _mixLess(d, value);
    return switch (value.field) {
      'comp_makeup' => less ? 0 : 6,
      'comp_thr' => less ? 2 : 4,
      'comp_ratio' => less ? 4 : 2,
      'comp_on' => 5,
      'comp_att' || 'comp_rel' => 3,
      _ => 1,
    };
  });

  /// How much louder the compressor of the mix makes the channel on average.
  /// The makeup in a mix is what its compressor takes away on average, which
  /// tells how loud the track is there. Null while something is read.
  double? _mixCompChange(MixTarget target) {
    final d = _MixDraft(target);
    if (_fixRefused(d.ch, 'comp_on') != null) return 0;
    _mixComp(d);
    if (d.waits) return null;
    final comp = target.mix.comp;
    // Without a compressor in the mix nothing tells what this one does.
    if (comp == null || d.values.isEmpty) return 0;
    double slope(double ratio) => ratio > 1 ? 1 - 1 / ratio : 0;
    final steep = slope(comp.ratio);
    final loud =
        comp.threshold +
        (_mixOffset(d) ?? 0) +
        (steep > 0 ? comp.makeup / steep : 0);
    double effect(Object? Function(String field) read) {
      double value(String field, double other) => switch (read(field)) {
        final num value => value.toDouble(),
        _ => other,
      };
      return value('comp_makeup', 0) -
          math.max(0, loud - value('comp_thr', loud)) *
              slope(value('comp_ratio', comp.ratio));
    }

    final plain = mixerProviderPolicy(
      engine.driver,
    ).plainProcessor(ProcessorPresetKind.compressor);
    final now =
        settingOf(d.ch, 'comp_on') == true &&
            !d.values.any((value) => plain?.containsKey(value.field) == true)
        ? effect((field) => settingOf(d.ch, field))
        : 0.0;
    return effect((field) => d.after[field]) - now;
  }

  /// A send of the channel to a loaded effect of this sound. A string tells
  /// why there is none.
  Object _mixEffectSend(int ch, EffectSound sound) {
    final effects = mixerProviderPolicy(engine.driver)
        .effects(
          [
            for (final slot in engine.fx)
              if (!slot.kept && !slot.bypass && slot.on)
                (slot: slot.slot, target: slot.target, type: slot.type),
          ],
          engine.destinationControls,
          engine.routing,
        )
        .where((effect) => effect.sound == sound)
        .toList();
    if (effects.isEmpty) return 'none is loaded on the mixer.';
    final slots = [
      for (final id in engine.supportedParams)
        if (_MixSend.levelPattern.firstMatch(id)?[1] case final slot?
            when _stripParamApplies(ch, id))
          int.parse(slot),
    ]..sort();
    for (final effect in effects) {
      for (final slot in slots) {
        if (_sendDestination(slot)?.$1 == effect.send &&
            _inactiveSendMode(slot) == null) {
          return slot;
        }
      }
    }
    return 'this channel has no send to one.';
  }

  void _mixEffect(_MixDraft d, EffectSound sound, double? db) {
    final name = sound == EffectSound.reverb ? 'Reverb' : 'Delay';
    final send = _mixEffectSend(d.ch, sound);
    if (send is! int) {
      if (db != null) d.notes.add('$name ${mixDb(db)}: $send');
      return;
    }
    final level = 'send${send}_level';
    if (_fixRefused(d.ch, level) case final reason?) {
      if (db != null) d.notes.add('$name: $reason');
      return;
    }
    if (_mixShown(d, level)?['hidden'] == true) {
      if (db != null) d.notes.add('$name: this send is not in use.');
      return;
    }
    final range = _fixRange(d.ch, level);
    final now = _fixNumber(d.ch, level);
    if (range == null || now == null) {
      d.waits = true;
      return;
    }
    String shown(double value) =>
        mixDb(value <= range.first ? double.negativeInfinity : value);
    final mute = _sendMuteField(level);
    if (db == null) {
      final muted =
          mute != null &&
          _stripParamApplies(d.ch, mute) &&
          settingOf(d.ch, mute) == mute.endsWith('_mute');
      if (muted) return;
      _mixPut(d, level, range.first);
      if (now > range.first) d.words.add('$name ${shown(now)} → −∞ dB');
      return;
    }
    final policy = mixerProviderPolicy(engine.driver);
    final tap = 'send${policy.sendTapSlot(send)}_tap';
    if (_stripParamApplies(d.ch, tap) && _fixNumber(d.ch, tap) == null) {
      d.waits = true;
      return;
    }
    final behind = policy.sendAfterFader(
      _stripParamApplies(d.ch, tap) ? _fixNumber(d.ch, tap) : null,
      _sendDestination(send)!.$1,
      engine.destinationControls,
    );
    if (behind != true) {
      d.notes.add(
        behind == null
            ? '$name: not set, as the place of this send is not known.'
            : '$name: not set, as this send is not behind the fader.',
      );
      return;
    }
    final value = _mixNumber(d, level, db, name, mixDb);
    if (mute != null) _mixPut(d, mute, !mute.endsWith('_mute'));
    if (value != null) d.words.add('$name ${shown(now)} → ${mixDb(value)}');
  }

  void _mixPan(_MixDraft d) {
    final place = d.target.mix.pan;
    if (!_mixHas(d, 'pan')) {
      if (place.abs() >= .01) {
        d.notes.add('Pan ${mixPan(place)}: this channel has none.');
      }
      return;
    }
    // The two sides of a pair stand for left and right.
    if (linkedChannels(d.ch).isNotEmpty) {
      d.notes.add('Pan: stays, as the channel is linked.');
      return;
    }
    final now = _fixNumber(d.ch, 'pan');
    if (now == null) {
      d.waits = true;
      return;
    }
    final scale = MixerPanScale.from(_mixShown(d, 'pan'));
    if (scale == null) {
      d.notes.add('Pan ${mixPan(place)}: the range is not known here.');
      return;
    }
    final value = scale.value(place);
    _mixPut(d, 'pan', value);
    d.words.add(
      'Pan ${mixPan(scale.position(now))} → ${mixPan(scale.position(value))}',
    );
  }

  double _faderToDb(double position) =>
      lawForDriver(engine.driver)?.toDb(position) ?? faderDb(position);

  double? _faderNow(int ch) => switch (_fixNumber(ch, 'fader')) {
    final position? => _faderToDb(position),
    _ => null,
  };

  /// How loud a channel is let through, with its groups. Null while its mute
  /// or its fader is not known.
  double? _mixHeard(int ch) {
    final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
    final muted = strip == null ? null : liveMuteOf(strip);
    if (muted == null) return null;
    return muted
        ? double.negativeInfinity
        : liveFaderOf(strip!) ?? _faderNow(ch);
  }

  /// The highest place for a fader in one go. A pair moves together.
  double _mixMost(int ch) {
    var most = double.infinity;
    for (final one in {ch, ...linkedChannels(ch)}) {
      final heard = _mixHeard(one), now = _faderNow(one);
      if (heard != null && now != null && heard > _heardFrom) {
        most = math.min(most, now + _mostUp);
      }
    }
    return most;
  }

  @override
  MixFader? mixFader(MixTarget target, {required bool comp}) {
    if (!_hasFaderLaw || _fixRefused(target.channel, 'fader') != null) {
      return null;
    }
    final offset = _mixOffset(_MixDraft(target));
    final now = _faderNow(target.channel), heard = _mixHeard(target.channel);
    final change = comp ? _mixCompChange(target) : 0.0;
    if (offset == null || now == null || heard == null || change == null) {
      return null;
    }
    return (
      now: now,
      planned: target.mix.level - offset,
      comp: change,
      most: _mixMost(target.channel),
      open: heard > _openFrom,
    );
  }

  void _mixLevel(_MixDraft d, double? fader) {
    final offset = _mixOffset(d);
    final now = _faderNow(d.ch);
    if (now == null || _mixHeard(d.ch) == null) d.waits = true;
    if (d.waits) return;
    if (offset == null) {
      d.notes.add('Level: $_unknownLevel');
      return;
    }
    if (!_hasFaderLaw) {
      d.notes.add('Level: the fader scale of this mixer is not known.');
      return;
    }
    final goal = fader ?? d.target.mix.level - offset;
    final most = _mixMost(d.ch);
    final wanted = math.min(goal, most);
    final law = lawForDriver(engine.driver);
    final grid = _faderGrid;
    final wire = law == null ? dbToPos(wanted) : law.fromDb(wanted);
    var value = grid?.readback(wire) ?? wire;
    // The nearest step can be above it.
    if (grid != null && value > 0 && _faderToDb(value) > most + .01) {
      value = grid.readback(math.max(0, value - 1 / grid.intervals));
    }
    _mixPut(d, 'fader', value);
    final after = _faderToDb(value);
    d.lowers = d.values.isNotEmpty && after < now!;
    d.words.add('Fader ${mixDb(now!)} → ${mixDb(after)}');
    if (goal > most + .05) {
      d.notes.add('Held back, as an open fader goes up 6 dB at most.');
    }
    final top = _faderToDb(1);
    if (wanted > top + .5) {
      d.notes.add('Level ${mixDb(wanted)}: the fader ends at ${mixDb(top)}.');
    }
    if (settingOf(d.ch, 'mute') == true) {
      d.notes.add('The channel is muted and stays muted.');
    }
  }
}
