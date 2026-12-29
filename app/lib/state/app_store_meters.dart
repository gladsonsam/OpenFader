part of 'app_store.dart';

// Meter/spectrum snapshots and stable meter notifiers. Owns no timer.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreMetersContract {
  MeterNote<List<double>> get _spectrum;
  MeterNote<AudioSpectrumFrame?> get _audioSpectrum;
  void _clearAudioSpectrumPeaks();
  void _syncMeters(double nowMs);
  void _emptyMeters();
  void _restMeters();
  bool get _metersShown;
  void _syncSpectrum();
  void _syncSelectedChannelMeters();
  ValueNotifier<double> get _masterMeter;
  bool _receiveSpectrumTarget(Map<String, dynamic> event);
  bool _expireSpectrumRequest(double now);
  void _forgetSpectrumTarget();
  bool _spectrumCommandAllowed(Map command);
  void _releaseSpectrumAccess();
  Map<String, MeterNote<double>> get _busMeters;
  ValueNotifier<double> get _levelDb;
  ValueNotifier<double> get levelDb;
}

// NaN is the unavailable sentinel, but ValueNotifier's equality check treats
// NaN as changed on every poll. Keep the first transition to unavailable while
// avoiding repeat strip builds and meter repaints until a measurement returns.
void _setMeterLevel(ValueNotifier<double> notifier, double value) {
  if (value.isNaN && notifier.value.isNaN) return;
  notifier.value = value;
}

typedef _SpectrumReceipt = ({
  int request, int access, int epoch, int target,
  List<int> sources, bool? priority, String position,
});

mixin _AppStoreMeters on _AppStoreContext {
  // --- meter notifiers (stable, updated in place) ---
  final List<MeterNote<double>> _meters = [];
  @override
  final MeterNote<double> _masterMeter = MeterNote(double.nan);
  final Map<int, BridgeTap> _taps = {};
  @override
  final Map<String, MeterNote<double>> _busMeters = {};
  final Map<int, double> _peakAtMs = {};

  final Map<String, MeterNote<OutputMeterVm>> _outputMeters = {};
  final _reductions = <int, MeterNote<MeterReduction?>>{};

  MeterReduction? _reduction(int ch) {
    if (!engine.connected) return null;
    // A main output without a strip reports with the meters of the outputs.
    if (ch < 0) {
      final reduction = engine
          .outputMeter(masterProcessingTarget)
          .compressorGr
          ?.reductionDb;
      return reduction == null || reduction.isEmpty
          ? null
          : (gate: 0, comp: reduction.reduce(math.max));
    }
    final gate = engine.grGate[ch];
    final comp = engine.grComp[ch];
    return gate == null || comp == null ? null : (gate: gate, comp: comp);
  }

  ValueListenable<MeterReduction?> reductionOf(int ch) =>
      _reductions.putIfAbsent(ch, () => MeterNote(_reduction(ch)));

  @override
  Listenable get reductionChanges => reductionOf(_channel);

  @override
  ValueListenable<OutputMeterVm> outputMeterFor(String target) => _outputMeters
      .putIfAbsent(target, () => MeterNote(engine.outputMeter(target)));

  @override
  bool outputIsMetered(String target) =>
      engine.outputMeterTargets.contains(target) ||
      engine.strips.any((s) => s.key == target && engine.hasMeter(s.ch));

  final _automixGain = MeterNote<double?>(null);
  final _stripAutomixGains = <int, MeterNote<double?>>{};
  final _dynamicsMeters = MeterNote<ChannelDynamicsMetersVm?>(null);
  @override
  final MeterNote<double> _levelDb = MeterNote(double.nan);
  @override
  final MeterNote<List<double>> _spectrum = MeterNote(const []);
  List<double>? _lastSyntheticBins;
  @override
  final MeterNote<AudioSpectrumFrame?> _audioSpectrum = MeterNote(null);
  final ValueNotifier<AudioSpectrumPeaks> _audioSpectrumPeaks = ValueNotifier(
    const AudioSpectrumPeaks.empty(),
  );
  AudioSpectrumFrame? _lastPeakFrame;

  @override
  void _syncMeters(double nowMs) {
    engine.expireMeterSamples();
    _noteMainEq();
    for (final entry in _reductions.entries) {
      entry.value.value = _reduction(entry.key);
    }
    while (_meters.length < engine.strips.length) {
      _meters.add(MeterNote(double.nan));
    }
    while (_meters.length > engine.strips.length) {
      _meters.removeLast().dispose();
    }
    final peaks = engine.stripMeterPeaks();
    for (var i = 0; i < engine.strips.length; i++) {
      final lv = peaks[i];
      _setMeterLevel(_meters[i], lv);
      final ch = engine.strips[i].ch;
      final tap = _taps.putIfAbsent(ch, () => BridgeTap());
      if (lv.isNaN) {
        _setMeterLevel(tap.db, double.nan);
        _setMeterLevel(tap.peakDb, double.nan);
        tap.clip.value = false;
        _peakAtMs.remove(ch);
        continue;
      }
      // Below the scale every level looks the same, so noise there must not
      // paint the ladders again.
      final db = lv > 0
          ? math.max(bridgeFloorDb, _linToDb(lv))
          : double.negativeInfinity;
      _setMeterLevel(tap.db, db);
      final prevPeak = tap.peakDb.value;
      if (!prevPeak.isFinite || db > prevPeak) {
        tap.peakDb.value = db;
        _peakAtMs[ch] = nowMs;
      } else if (nowMs - (_peakAtMs[ch] ?? nowMs) > 1200) {
        // ~12 dB/s peak fall after a 1.2 s hold.
        tap.peakDb.value =
            math.max(prevPeak - 1.0, math.max(db, bridgeFloorDb));
      }
      tap.clip.value = db.isFinite && db >= -0.5;
    }
    double rowMeter(String id) {
      final target = _processingTargetForAccessBus(id);
      if (id.startsWith('send:')) {
        final index = engine.strips.indexWhere((strip) => strip.key == target);
        return index < 0 ? double.nan : _meters[index].value;
      }
      final measured = engine.outputMeter(target);
      return measured.available ? measured.peak : double.nan;
    }

    _setMeterLevel(_masterMeter, rowMeter(_busId));
    for (final entry in _busMeters.entries) {
      _setMeterLevel(entry.value, rowMeter(entry.key));
    }
    for (final entry in _outputMeters.entries) {
      entry.value.value = engine.outputMeter(entry.key);
    }
    _syncSelectedChannelMeters();
    _syncSpectrum();
  }

  /// Empty tracks, without a level, a peak or the sign for no measurement.
  @override
  void _emptyMeters() {
    engine.dropMeterSamples();
    _syncMeters(_nowMs());
    for (final level in [..._meters, _masterMeter, ..._busMeters.values]) {
      level.value = 0;
    }
    for (final tap in _taps.values) {
      tap.db.value = double.negativeInfinity;
    }
  }

  /// Whether an open page draws a level.
  @override
  bool get _metersShown =>
      _meters.any((note) => note.shown) ||
      _taps.values.any((tap) => tap.shown) ||
      _masterMeter.shown ||
      _busMeters.values.any((note) => note.shown) ||
      _outputMeters.values.any((note) => note.shown) ||
      _reductions.values.any((note) => note.shown) ||
      _levelDb.shown ||
      _dynamicsMeters.shown ||
      _automixGain.shown ||
      _stripAutomixGains.values.any((note) => note.shown);

  /// No page draws the levels and none come. The next page starts with silence
  /// where there is a level, not with the last one.
  @override
  void _restMeters() {
    for (final level in [..._meters, _masterMeter, ..._busMeters.values]) {
      if (!level.value.isNaN) level.value = 0;
    }
    for (final tap in _taps.values) {
      if (!tap.db.value.isNaN) tap.db.value = double.negativeInfinity;
      _setMeterLevel(tap.peakDb, double.nan);
      tap.clip.value = false;
    }
    _peakAtMs.clear();
    for (final output in _outputMeters.values) {
      final OutputMeterVm(:levels, :inferred) = output.value;
      output.value = OutputMeterVm(
        levels: List.filled(levels.length, 0),
        inferred: inferred,
      );
    }
    for (final reduction in _reductions.values) {
      reduction.value = null;
    }
    if (!_levelDb.value.isNaN) _levelDb.value = -90;
    _dynamicsMeters.value = null;
    for (final gain in [_automixGain, ..._stripAutomixGains.values]) {
      gain.value = null;
    }
  }

  @override
  void _syncSelectedChannelMeters() {
    final ci = engine.strips.indexWhere((s) => s.ch == _channel);
    final lv = ci >= 0 && ci < _meters.length ? _meters[ci].value : double.nan;
    // The dynamics graphs end at or above this level. Noise below it would
    // build them again with the same picture.
    _setMeterLevel(
        _levelDb, lv.isNaN ? double.nan : math.max(-90.0, _linToDb(lv)));
    _automixGain.value = engine.freshAutomixGain(_channel);
    for (final entry in _stripAutomixGains.entries) {
      entry.value.value = engine.freshAutomixGain(entry.key);
    }
    final channels = engine.dynamicsMeterChannels;
    final dynamics = channels == null || channels.contains(_channel)
        ? engine.dynamicsMeters[_channel]
        : null;
    _dynamicsMeters.value = dynamics == null
        ? null
        : ChannelDynamicsMetersVm(
            gateIn: dynamics['gate_in'],
            gateReduction: dynamics['gate_reduction'],
            gateOut: dynamics['gate_out'],
            compIn: dynamics['comp_in'],
            compReduction: dynamics['comp_reduction'],
            compOut: dynamics['comp_out'],
          );
  }

  @override
  void _syncSpectrum() {
    // Legacy synthetic bins remain exclusively on the demo path.
    final bins = mixerProviderPolicy(engine.driver).syntheticSpectrum
        ? engine.spectrum[_channel]
        : null;
    final visibleBins = engine.connected ? bins : null;
    // Engine spectrum frames replace their list. Repeated meter/GR updates
    // can reuse that snapshot without allocating or rebuilding the graph.
    if (!identical(visibleBins, _lastSyntheticBins)) {
      _lastSyntheticBins = visibleBins;
      _spectrum.value = visibleBins == null
          ? const []
          : List.unmodifiable(visibleBins);
    }
    final frame = engine.audioSpectrum;
    if (frame != null && !frame.isFresh) engine.clearAudioSpectrum();
    _audioSpectrum.value = engine.connected &&
            _spectrumRequest == null &&
            frame != null &&
            frame.isFresh &&
            _acceptSpectrum(frame)
        ? frame
        : null;
    final measured = _audioSpectrum.value;
    if (measured == null) {
      _clearAudioSpectrumPeaks();
    } else if (!identical(measured, _lastPeakFrame)) {
      final previous = _lastPeakFrame;
      // A gap can outlast expiry between polls even if a fresh frame has
      // already replaced the old one. Do not carry peaks across that gap.
      if (previous != null &&
          measured.receivedAt.difference(previous.receivedAt) >=
              AudioSpectrumFrame.expiry) {
        _clearAudioSpectrumPeaks();
      }
      _lastPeakFrame = measured;
      _audioSpectrumPeaks.value = _audioSpectrumPeaks.value
          .include(measured, seconds: spectrumPeakHold);
    }
  }

  @override
  void _clearAudioSpectrumPeaks() {
    _lastPeakFrame = null;
    _audioSpectrumPeaks.value = const AudioSpectrumPeaks.empty();
  }

  @override
  void resetAudioSpectrumPeaks() {
    _clearAudioSpectrumPeaks();
    // A visibility change starts a new hold with the next incoming frame,
    // rather than seeding it again from the cached pre-toggle measurement.
    _lastPeakFrame = engine.audioSpectrum;
  }

  @override
  ValueNotifier<double> meterOf(int ch) {
    final i = engine.strips.indexWhere((s) => s.ch == ch);
    if (i < 0) return _masterMeter;
    while (_meters.length <= i) {
      _meters.add(MeterNote(double.nan));
    }
    return _meters[i];
  }

  @override
  ValueNotifier<double> get masterMeter => _masterMeter;

  // ------------------------------------------------------------------
  // MetersStore
  // ------------------------------------------------------------------
  @override
  bool get online => _online;

  @override
  bool get demo => _demo;

  @override
  List<BridgeGroup> get groups {
    final cached = _groupsCache;
    if (cached != null) return cached;
    BridgeLadder ladder(Strip strip) {
      final identity = captureNameTarget(strip.ch);
      final tag = identity?.compactLabel ?? identity?.label ??
          plainKey(strip.key);
      final name = engine.givenName(strip);
      final named = name.isNotEmpty && name != '-';
      return BridgeLadder(
          ch: strip.ch,
          label: named ? name : tag,
          sub: named ? tag : '');
    }
    final built = (!_online || engine.strips.isEmpty)
        ? const <BridgeGroup>[]
        : _bridgeGroups(ladder);
    _groupsCache = built;
    return built;
  }

  /// A bank for each kind of strip: the main output, then the others in the
  /// order of the mixer.
  List<BridgeGroup> _bridgeGroups(BridgeLadder Function(Strip) ladder) {
    const main = 'Main';
    final banks = <String, List<BridgeLadder>>{main: []};
    for (final strip in engine.strips) {
      if (!engine.hasConnector(strip.ch) || !engine.hasMeter(strip.ch)) {
        continue;
      }
      final family = engine.topology.where((family) {
        final first = (family['first'] as num?)?.toInt() ?? 0;
        final count = (family['count'] as num?)?.toInt() ?? 0;
        return strip.ch >= first && strip.ch < first + count;
      }).firstOrNull;
      final title = switch (family?['kind']) {
        'in' || null => 'Channels',
        'bus' => 'Buses',
        'mtx' => 'Matrices',
        'main' => main,
        // Without its numbers, which stand under the meters.
        _ => '${family?['label'] ?? 'Channels'}'
            .replaceFirst(RegExp(r'\s+\d+\s*-\s*\d+$'), ''),
      };
      banks.putIfAbsent(title, () => []).add(ladder(strip));
    }
    return List.unmodifiable([
      for (final MapEntry(key: title, value: ladders) in banks.entries)
        if (ladders.isNotEmpty)
          BridgeGroup(key: title, title: title, ladders: ladders),
    ]);
  }

  @override
  BridgeTap tapOf(int ch) => _taps.putIfAbsent(ch, () => BridgeTap());

  @override
  List<BridgeOutputGroup> get physicalOutputGroups {
    final policy = mixerProviderPolicy(engine.driver);
    final groups = <String, List<BridgeOutputMeter>>{};
    for (final target in engine.outputMeterTargets) {
      final port = policy.physicalMeterPort(target);
      if (port == null) continue;
      groups
          .putIfAbsent(port.group, () => [])
          .add(BridgeOutputMeter(target, port.label, stereo: port.stereo));
    }
    return [
      for (final entry in groups.entries)
        BridgeOutputGroup(entry.key, entry.value),
    ];
  }

  void _resetSpectrumTarget() {
    engine.clearAudioSpectrum();
    engine.spectrum.clear();
    _spectrum.value = const [];
    _audioSpectrum.value = null;
    _clearAudioSpectrumPeaks();
  }

  /// The app moves the analyzer along with the open page by itself. The
  /// request number keeps a failure out of the notices about user changes.
  void _followSpectrum(int? ch) => _send(Cmds.spectrumTarget(
    ch,
    requestId: ++_spectrumSequence,
    epoch: engine.syncEpoch,
  ));

  bool get canTargetChannelSpectrum =>
      canTargetSpectrum &&
      accessFamilyAllowed(AccessFamily.masterDsp) && !locked;

  Object? _channelSpectrumOwner;
  int? _channelSpectrumSession;
  int? _channelSpectrumStrip;
  int _spectrumSequence = 0;
  ({int id, int target, int? pin, bool priority, int access})? _spectrumRequest;
  double _spectrumDeadline = 0;
  SpectrumSelection? _spectrumSelection;
  _SpectrumReceipt? _sourceReceipt;
  int? _spectrumPin;
  bool _soloPriority = false;
  (int, int, int?)? _sourceScope;
  (int, int, int?) get _liveSpectrumScope =>
      (engine.session, controlAccessEpoch, engine.syncEpoch);
  String? _spectrumNotice;

  @override
  String? get spectrumNotice => _spectrumNotice;

  @override
  void _forgetSpectrumTarget({bool clearPin = true}) {
    _channelSpectrumOwner = null;
    _channelSpectrumSession = null;
    _channelSpectrumStrip = null;
    _spectrumSelection = null;
    _spectrumRequest = null;
    _sourceReceipt = null;
    _spectrumNotice = null;
    if (clearPin) {
      _sourceScope = null;
      _spectrumPin = null;
      _soloPriority = false;
    }
  }

  @override
  void _releaseSpectrumAccess() {
    _sourceScope = null;
    _spectrumPin = null;
    _soloPriority = false;
    if (_channelSpectrumOwner == null) return;
    _spectrumSelection = null;
    _spectrumRequest = null;
    _sourceReceipt = null;
    _resetSpectrumTarget();
    if (_channelSpectrumSession == engine.session && engine.connected &&
        !PrefsService.instance.accessSaving && engine.clientPolicy?.waiting != true) {
      _followSpectrum(null);
    }
  }

  @override
  bool get canTargetSpectrum =>
      engine.connected && engine.syncEpoch != null &&
      mixerProviderPolicy(engine.driver)
          .channelSpectrumTarget(engine.destinationControls);

  bool _sourceAllowed(int ch) {
    final strip = engine.strips.where((s) => s.ch == ch).singleOrNull;
    final lock = engine.locks[ch];
    return strip != null && strip.key.isNotEmpty &&
        accessTargetAllowed(strip.key) && (lock == null || lock == engine.clientId);
  }

  bool _spectrumPositionAllowed() {
    if (!canTargetSpectrum || !_sourceAllowed(_channel) ||
        PrefsService.instance.accessSaving ||
        engine.clientPolicy?.allowMain == false) {
      return false;
    }
    final settings = rtaSettings;
    // A provider without shared settings still lets a client pick the source.
    return settings.isEmpty
        ? accessFamilyAllowed(AccessFamily.masterDsp)
        : settings.every(_accessDestinationAllowed);
  }

  @override
  bool _spectrumCommandAllowed(Map command) {
    final request = _spectrumRequest;
    return request != null && command['request_id'] == request.id &&
        command['epoch'] == engine.syncEpoch && command['ch'] == request.target &&
        request.access == controlAccessEpoch && _sourceScope == _liveSpectrumScope &&
        (command['solo_priority'] == true) == request.priority &&
        _spectrumPositionAllowed() && _sourceAllowed(request.target) &&
        (!request.priority || accessFamilyAllowed(AccessFamily.channelSolo));
  }

  bool _acceptSpectrum(AudioSpectrumFrame frame) {
    final receipt = _sourceReceipt;
    if (receipt == null) {
      // Shared meters and earlier hosts can still display their own strip.
      final position = _spectrumSelection;
      return frame.priorityBase == null &&
          (frame.ch == null || frame.ch == _channel) &&
          (position == null || frame.epoch > position.epoch ||
              frame.epoch == position.epoch && frame.position == position.position);
    }
    final ch = frame.ch;
    if (ch == null || _sourceScope != _liveSpectrumScope ||
        frame.selectorEpoch != receipt.epoch || frame.epoch < receipt.epoch ||
        !receipt.sources.contains(ch) || !_sourceAllowed(ch)) {
      return false;
    }
    if (receipt.priority == true) return frame.priorityBase == receipt.target;
    return frame.priorityBase == null && ch == receipt.target &&
        frame.position == receipt.position;
  }

  @override
  bool get spectrumMatchesEq {
    final frame = _audioSpectrum.value;
    return frame != null && frame.isFresh && frame.ch == _channel &&
        frame.priorityBase == null && _spectrumRequest == null &&
        (!canTargetSpectrum || spectrumSelection != null) &&
        !_soloPriority && (_spectrumPin == null || _spectrumPin == _channel);
  }

  @override
  SpectrumSourceView? spectrumSource(Object owner) {
    final receipt = _sourceReceipt;
    if (receipt == null || !identical(owner, _channelSpectrumOwner) ||
        _channelSpectrumSession != engine.session ||
        _channelSpectrumStrip != _channel || _sourceScope != _liveSpectrumScope ||
        _spectrumRequest != null || !_spectrumPositionAllowed() ||
        !_sourceAllowed(receipt.target)) {
      return null;
    }
    final frame = _audioSpectrum.value;
    if (frame == null) {
      // No ambiguous solo can authorize a retarget. Permit only turning
      // priority off on the same confirmed lease.
      if (receipt.priority != true || engine.audioSpectrum?.isFresh == true) {
        return null;
      }
    } else if (!frame.isFresh || !_acceptSpectrum(frame)) {
      return null;
    }
    return (
      request: receipt.request,
      epoch: frame?.epoch ?? receipt.epoch,
      access: receipt.access,
      base: receipt.target,
      pinned: _spectrumPin,
      actual: frame?.ch,
      priority: receipt.priority == true || accessFamilyAllowed(AccessFamily.channelSolo)
          ? receipt.priority : null,
    );
  }

  @override
  List<SpectrumSourceOption> spectrumSourceOptions(SpectrumSourceView view,
      {required Object owner}) {
    final receipt = _sourceReceipt;
    if (receipt == null || view.actual == null || spectrumSource(owner) != view) {
      return const [];
    }
    final options = <SpectrumSourceOption>[];
    for (final ch in receipt.sources) {
      if (!_sourceAllowed(ch)) continue;
      final identity = captureNameTarget(ch);
      if (identity == null) continue;
      options.add((
        ch: ch,
        key: identity.key,
        label: identity.label ?? plainKey(identity.key),
        name: identity.givenName,
      ));
    }
    return options;
  }

  @override
  void setSpectrumSource(SpectrumSourceView view,
      {required Object owner, SpectrumSourceOption? pin, bool? priority}) {
    if (view != spectrumSource(owner)) return;
    final target = priority == null ? pin?.ch : _spectrumPin;
    final solo = priority ?? _soloPriority;
    if (priority != null && (view.priority == null || pin != null)) return;
    if (target == _spectrumPin && solo == _soloPriority) return;
    if (view.actual == null && (priority != false || target != _spectrumPin)) return;
    if (pin != null && !spectrumSourceOptions(view, owner: owner).contains(pin)) return;
    if (_sourceReceipt?.sources.contains(target ?? _channel) != true) return;
    _requestSpectrum(spectrumEpoch: view.epoch, change: (pin: target, priority: solo));
  }

  // The private position receipt belongs to the measured strip. The
  // open EQ may be showing a different strip's pinned analyzer.
  @override
  SpectrumSelection? get spectrumSelection {
    final selection = _spectrumSelection;
    final frame = _audioSpectrum.value;
    if (selection == null || frame == null || !frame.isFresh || frame.isShared ||
        _channelSpectrumOwner == null || _spectrumRequest != null ||
        _sourceScope != _liveSpectrumScope || _soloPriority ||
        _channelSpectrumStrip != _channel || frame.ch != (_spectrumPin ?? _channel) ||
        (frame.selectorEpoch ?? frame.epoch) != selection.epoch ||
        frame.position != selection.position || !_spectrumPositionAllowed() ||
        !_sourceAllowed(frame.ch!)) {
      return null;
    }
    return (epoch: frame.epoch, position: selection.position, choices: selection.choices);
  }

  @override
  void setSpectrumPosition(SpectrumSelection current, String position,
      {required Object owner}) {
    if (!identical(owner, _channelSpectrumOwner) ||
        current != spectrumSelection || current.position == position ||
        !current.choices.contains(position)) {
      return;
    }
    _requestSpectrum(position: position, spectrumEpoch: current.epoch);
  }

  @override
  int? spectrumResumeToken(Object owner) {
    if (!identical(owner, _channelSpectrumOwner) ||
        _channelSpectrumSession != engine.session ||
        _channelSpectrumStrip != _channel ||
        (_sourceScope != null && _sourceScope != _liveSpectrumScope) ||
        _spectrumRequest != null ||
        _audioSpectrum.value?.isFresh == true ||
        engine.audioSpectrum?.isFresh == true ||
        !_spectrumPositionAllowed() || !_sourceAllowed(_spectrumPin ?? _channel)) {
      return null;
    }
    return _spectrumSequence;
  }

  @override
  void resumeSpectrum(int token, {required Object owner}) {
    if (spectrumResumeToken(owner) == token) _requestSpectrum(resume: true);
  }

  void _requestSpectrum({String? position, int? spectrumEpoch,
      bool resume = false, ({int? pin, bool priority})? change}) {
    final pin = change == null ? _spectrumPin : change.pin;
    final priority = change?.priority ?? _soloPriority;
    final target = pin ?? _channel;
    if (!_sourceAllowed(target) ||
        ((priority || pin != null) && !_spectrumPositionAllowed()) ||
        (priority && !accessFamilyAllowed(AccessFamily.channelSolo))) {
      _spectrumNotice = 'Source unavailable';
      _releaseSpectrumAccess();
      return;
    }
    _sourceScope = _liveSpectrumScope;
    final request = _spectrumRequest = (id: ++_spectrumSequence, target: target,
        pin: pin, priority: priority, access: controlAccessEpoch);
    _spectrumDeadline = _nowMs() + 4000;
    _spectrumNotice = null;
    _spectrumSelection = null;
    _sourceReceipt = null;
    _resetSpectrumTarget();
    _send(Cmds.spectrumTarget(target, requestId: request.id, epoch: engine.syncEpoch,
        spectrumEpoch: spectrumEpoch, resume: resume, position: position,
        soloPriority: priority));
  }

  @override
  bool _expireSpectrumRequest(double now) {
    if (_spectrumRequest == null || now < _spectrumDeadline) return false;
    _spectrumRequest = null;
    _spectrumNotice = 'Analyzer unconfirmed';
    return true;
  }

  @override
  bool _receiveSpectrumTarget(Map<String, dynamic> event) {
    final request = _spectrumRequest;
    if (request == null || event['request_id'] != request.id ||
        _sourceScope != _liveSpectrumScope || _channelSpectrumSession != engine.session ||
        event['epoch'] != engine.syncEpoch || event['ch'] != request.target ||
        _channelSpectrumStrip != _channel) {
      return false;
    }
    _spectrumRequest = null;
    final message = event['message'];
    _spectrumNotice = message is String && message.isNotEmpty ? plainMessage(message) : null;
    final result = event['selection'];
    if (result is Map && _spectrumNotice == null) {
      final epoch = result['epoch'];
      final position = result['position'];
      final choices = result['choices'];
      final sources = result['sources'];
      final priority = result['solo_priority'];
      if (epoch is int && epoch >= 0 && position is String &&
          position.trim().isNotEmpty && choices is List &&
          choices.every((v) => v is String && v.trim().isNotEmpty) &&
          choices.toSet().length == choices.length &&
          (choices.isEmpty || choices.contains(position))) {
        if (sources is List && sources.isNotEmpty &&
            sources.every((ch) => ch is int && engine.strips.any((s) => s.ch == ch)) &&
            sources.toSet().length == sources.length && sources.contains(request.target) &&
            (priority == null || priority is bool) && (priority ?? false) == request.priority) {
          _sourceReceipt = (request: request.id, epoch: epoch, access: request.access,
              target: request.target, sources: List<int>.unmodifiable(sources),
              position: position, priority: priority as bool?);
          _spectrumPin = request.pin;
          _soloPriority = request.priority;
        }
        if (choices.length > 1 && !request.priority &&
            (sources == null || _sourceReceipt != null)) {
          _spectrumSelection = (epoch: epoch, position: position,
              choices: List<String>.unmodifiable(choices));
        }
      }
    }
    if ((request.priority || request.pin != null) && _sourceReceipt == null) {
      _spectrumNotice ??= 'Source unconfirmed';
    }
    _syncSpectrum();
    return true;
  }

  @override
  void setChannelSpectrumActive(bool active, {Object? owner}) {
    if (!active && owner != null && !identical(owner, _channelSpectrumOwner)) {
      return;
    }
    if (active && !canTargetChannelSpectrum) return;
    final current = _channelSpectrumSession == engine.session;
    if (!active) {
      _forgetSpectrumTarget(clearPin: !current);
      if (!current || !engine.connected) return;
      _resetSpectrumTarget();
      _followSpectrum(null);
      return;
    }
    if (_sourceScope != null && _sourceScope != _liveSpectrumScope) {
      _forgetSpectrumTarget();
    }
    _channelSpectrumOwner = owner;
    if (current && _channelSpectrumStrip == _channel) return;
    _channelSpectrumSession = engine.session;
    _channelSpectrumStrip = _channel;
    if (current && _spectrumPin != null && _sourceReceipt != null) {
      // A pin follows its measured source across EQ swipes without touching
      // the shared selector, or reclaiming it after a peer takeover.
      _syncSpectrum();
      return;
    }
    _requestSpectrum();
  }

  @override
  ValueNotifier<double> get levelDb => _levelDb;

  @override
  ValueListenable<double>? get inputLevelDb =>
      engine.metersInput(_channel) ? _levelDb : null;

  @override
  ValueNotifier<List<double>> get spectrum => _spectrum;

  @override
  ValueNotifier<AudioSpectrumFrame?> get audioSpectrum => _audioSpectrum;

  @override
  ValueNotifier<AudioSpectrumPeaks> get audioSpectrumPeaks =>
      _audioSpectrumPeaks;

  @override
  int get spectrumPeakHold => PrefsService.instance.spectrumPeakHold;

  @override
  Future<void> setSpectrumPeakHold(int seconds) async {
    await PrefsService.instance.setSpectrumPeakHold(seconds);
    resetAudioSpectrumPeaks();
  }

  @override
  bool get hasDynamicsMeters => engine.dynamicsMetersSupported;
  @override
  bool get hasGateMeters => mixerProviderPolicy(engine.driver).gateMeters;
  @override
  bool get hasLevelMeter => engine.hasMeter(_channel);

  @override
  String? get dynamicsMetersUnavailableReason {
    if (!hasDynamicsMeters) return null;
    final channels = engine.dynamicsMeterChannels;
    if (channels != null && !channels.contains(_channel)) {
      return 'This channel has no meters for this.';
    }
    return _dynamicsMeters.value == null
        ? 'Waiting for the meters'
        : null;
  }

  @override
  ValueListenable<ChannelDynamicsMetersVm?> get dynamicsMeters =>
      _dynamicsMeters;

  @override
  ValueListenable<double?> get automixGain => _automixGain;

  @override
  double? grDb(DynKind kind) {
    final measured = _dynamicsMeters.value;
    final m = hasDynamicsMeters
        ? (kind == DynKind.gate
            ? measured?.gateReduction
            : measured?.compReduction)
        : (kind == DynKind.gate
            ? engine.grGate[_channel]
            : engine.grComp[_channel]);
    return m != null && m.isFinite ? -math.max(0.0, m) : null;
  }
}
