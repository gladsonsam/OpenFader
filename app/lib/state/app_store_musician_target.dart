part of 'app_store.dart';

typedef _TargetProcessor = ({
  String target,
  int revision,
  int scope,
  FxAlgorithm algorithm,
});

typedef _TargetRoute = ({
  _TargetProcessor? processor,
  int ch,
  String key,
  String field,
  String target,
  int generation,
  int revision,
  double observed,
  String guard,
});

typedef _TargetProof = ({
  _TargetRoute? route,
  PieceBinding binding,
  List<String> strips,
  List<String> outputs,
  List<String> fields,
  double db,
});

final class _TargetNote extends ValueNotifier<MusicianTargetLevel?> {
  _TargetNote(super.value);
  bool get observed => hasListeners;
}

/// Pinned levels use a private review for one physical control. Reading or
/// dragging a tile never changes the current strip, bank, bus or group.
final class _MusicianTargets {
  final AppStore store;
  _MusicianTargets(this.store);

  final _notes = <(String?, String), (PagePiece, _TargetNote)>{};
  final _gestures = <_TargetGesture>{};
  MusicianTargetProfile? _profile, _main;

  MusicianTargetProfile? _forTile(PagePiece tile) =>
      tile.mix == 'main' ? _main : _profile;

  Object? _owner, _inspecting;
  int _attempts = 0;
  double _nextRead = 0;
  Future<void>? _inspection;
  Future<void> _lane = Future.value();
  _MixRequest? _request;
  bool Function()? _guard;
  bool _disposed = false;

  bool get _incomplete =>
      _profile == null ||
      (_main == null ||
              store._faderGrid?.intervals != _main!.levels.length - 1) &&
          _notes.values.any(
            (e) => e.$2.observed && e.$1.mix == 'main' && candidate(e.$1),
          );

  Object? get context {
    if (_disposed) return null;
    final scope = store._mixScope, endpoint = store.musicianEndpoint;
    if (scope == null ||
        endpoint == null ||
        !store._hasFaderLaw ||
        mixerProviderPolicy(scope.driver).offlineValues) {
      return null;
    }
    return (
      scope.driver,
      scope.writer,
      scope.client,
      scope.session,
      scope.epoch,
      scope.access,
      endpoint,
    );
  }

  Future<void> inspect() {
    final owner = context;
    if (owner == null ||
        owner == _owner && (!_incomplete || _gestures.isNotEmpty)) {
      return Future.value();
    }
    if (_inspecting == owner) return _inspection!;
    if (_owner != owner) _attempts = 0;
    _attempts++;
    _inspecting = owner;
    return _inspection = _load(owner).whenComplete(() {
      if (_inspecting == owner) _inspecting = null;
    });
  }

  Future<void> _load(Object owner) async {
    final result = await _send('target_inspect', () => owner == context);
    if (context != owner) return;
    final law = lawForDriver(store.engine.driver);
    _profile = MusicianTargetProfile.parse(result, law);
    _main = MusicianTargetProfile.parseMain(result, law, store._faderGrid);
    _owner = owner;
    _nextRead = store._nowMs() + 800 * _attempts;
    sync();
    store._targetProfileChanged();
  }

  /// Whether every level goes through a review. Otherwise the level of the
  /// open mix stays an ordinary fader.
  bool get _reviewed =>
      mixerProviderPolicy(store.engine.driver).reviewMonitorTiles;

  /// Whether the mixer was asked and has levels for a mix that is not open.
  bool get _fixedMixes =>
      store.engine.functions?.contains('fixed_mix_levels') == true &&
      !mixerProviderPolicy(store.engine.driver).offlineValues;

  // Keep a reserved input-to-monitor control on the guarded path even
  // while the profile is loading, interrupted, or unable to be parsed.
  bool candidate(PagePiece tile) {
    final reviewed = _reviewed;
    if (!reviewed && (tile.mix == 'main' || store._musicianMixOpen(tile.mix))) {
      return false;
    }
    if (supports(tile)) return true;
    if (!tile.valid ||
        tile.control != PieceKind.level ||
        !reviewed && !_fixedMixes) {
      return false;
    }
    final strip = store.engine.strips
        .where((s) => s.key == tile.strip)
        .singleOrNull;
    if (tile.mix == 'main') {
      return store.sendsOnFaders &&
          (strip == null || store._presetFamily(strip.ch)?['kind'] == 'in');
    }
    return store._routes[tile.mix]?.master == null &&
        (!reviewed ||
            strip == null ||
            store._presetFamily(strip.ch)?['kind'] == 'in' ||
            mixerProviderPolicy(store.engine.driver)
                    .monitorRouteField(strip.key) !=
                null);
  }

  bool supports(PagePiece tile) {
    final profile = _forTile(tile);
    return tile.control == PieceKind.level &&
        tile.valid &&
        profile != null &&
        (!profile.isMain ||
            store.sendsOnFaders &&
                store._faderGrid?.intervals == profile.levels.length - 1) &&
        profile.sources.contains(tile.strip) &&
        profile.destinations.contains(tile.mix) &&
        _owner == context;
  }

  /// Whether a fader for [strip] can stay in [mix] while another one is open.
  bool offers(String strip, String mix) {
    final profile = mix == 'main' ? _main : _profile;
    return profile != null &&
        _owner == context &&
        profile.sources.contains(strip) &&
        profile.destinations.contains(mix);
  }

  /// The mixer was read and has no such level.
  bool missing(PagePiece tile) {
    if (mixerProviderPolicy(store.engine.driver).offlineValues) return true;
    final profile = _forTile(tile);
    return profile != null &&
        _owner == context &&
        !(profile.sources.contains(tile.strip) &&
            profile.destinations.contains(tile.mix));
  }

  /// Still to be read. After some attempts only the user tries again.
  bool loading(PagePiece tile) =>
      _inspecting != null ||
      _owner != context ||
      _forTile(tile) == null && _attempts < 3;

  String? unavailable(PagePiece tile) {
    if (tile.mix == 'main' &&
        store.engine.clientPolicy?.allowMainFaders == false) {
      return 'Main faders locked';
    }
    if (!supports(tile)) {
      return tile.mix == 'main' ? 'Check Main' : 'Send not read yet';
    }
    if (store._musicianBus(tile.mix) == null) return 'Check mix access or lock';
    if (resolve(tile) != null) return null;
    final engine = store.engine;
    final source = engine.strips.where((s) => s.key == tile.strip).singleOrNull;
    if (source == null || !store._mixMemberAvailable(source.key)) {
      return 'Check source access or lock';
    }
    final field = mixerProviderPolicy(engine.driver)
        .monitorRouteField(source.key);
    if (field != null && tile.mix != 'main') {
      final state = _route(source.ch, source.key, field);
      if (state.reason != null) return state.reason;
    }
    return 'Check linked levels and access';
  }

  // The live return meter key and rack control target are both supplied
  // by the driver. Never infer a slot from a name, number or display order.
  (_TargetProcessor?, String?) _processor(
    String key,
    int generation,
    Map guard,
    ProviderMonitorProcessor spec,
  ) {
    final local = spec.local(guard);
    if (local != true) {
      return (null, local == false ? 'USB return active' : 'Check FX source');
    }
    final engine = store.engine;
    final rack = engine.fx
        .where((slot) => slot.returnMeter == key)
        .singleOrNull;
    final algorithm = rack?.algorithm, target = rack?.controlTarget;
    final token = rack?.guard;
    final scope = token is Map ? token['scope_revision'] : null;
    if (rack == null ||
        algorithm == null ||
        target == null ||
        target.isEmpty ||
        algorithm.driver != engine.driver ||
        algorithm.epoch != engine.syncEpoch ||
        algorithm.generation != generation ||
        scope is! int ||
        scope < 0 ||
        engine.fx.where((s) => s.controlTarget == target).singleOrNull !=
            rack ||
        engine.fx.where((s) => s.slot == rack.slot).singleOrNull != rack ||
        engine.fxTypes.where((t) => t['id'] == algorithm.name).singleOrNull ==
            null) {
      return (null, 'Check FX slot');
    }
    if (store._fxReplacements.values.any((r) => r.before.slot == rack.slot) ||
        store._destinationHasPending(target)) {
      return (null, 'FX busy');
    }
    // Reading a mode here grants no rack or insert editing rights.
    final mode = engine.destinationControls
        .where(
          (c) =>
              c.surface == spec.surface &&
              c.id == spec.control &&
              c.members.contains(key),
        )
        .singleOrNull;
    final revision = mode?.revision;
    if (mode == null ||
        !mode.available ||
        mode.authority != 'verified' ||
        mode.generation != generation ||
        mode.epoch != algorithm.epoch ||
        mode.targetName != algorithm.name ||
        mode.target != target ||
        revision == null ||
        revision < 0) {
      return (null, 'Check FX mode');
    }
    if (mode.value != spec.send) return (null, 'Insert mode');
    return (
      (target: target, revision: revision, scope: scope, algorithm: algorithm),
      null,
    );
  }

  // A monitor user needs proof of the current source. Observing a route
  // does not require or grant permission to change its selector or trim.
  ({_TargetRoute? route, String? reason}) _route(
    int ch,
    String key,
    String field,
  ) {
    const unavailable = (route: null, reason: 'Check source or trim');
    final engine = store.engine;
    final provider = mixerProviderPolicy(engine.driver);
    final stage = provider.inputRouteStage(field);
    if (stage == null ||
        engine.routingCaps['supported'] != true ||
        engine.routingCaps['epoch'] != engine.syncEpoch ||
        ps.isPending(store._maps, ch, field)) {
      return unavailable;
    }
    final row = engine.routing
        .where(
          (r) =>
              r['strip'] == ch &&
              r['key'] == key &&
              r['target'] == stage.target,
        )
        .singleOrNull;
    final guard = row?['guard'];
    if (guard is! Map || inputRouteMembers(row)?.singleOrNull != ch) {
      return unavailable;
    }
    final observed = SendReceipt.number(guard[stage.observed]);
    final generation = guard['generation'] as int;
    final revision = guard['revision'] as int;
    if (observed == null ||
        generation < 0 ||
        revision < 0 ||
        engine.valueKnown(ch, field) &&
            (SendReceipt.number(engine.params[ch]?[field]) != observed ||
                SendReceipt.number(store._maps.confirmed[ch]?[field]) !=
                    observed)) {
      return unavailable;
    }
    final spec = provider.monitorProcessor(key);
    final (processor, reason) = spec == null
        ? (null, null)
        : _processor(key, generation, guard, spec);
    if (reason != null) return (route: null, reason: reason);
    return (
      route: (
        processor: processor,
        ch: ch,
        key: key,
        field: field,
        target: stage.target,
        generation: generation,
        revision: revision,
        observed: observed,
        guard: jsonEncode(
          processor == null
              ? guard
              : [
                  guard,
                  processor.target,
                  processor.revision,
                  processor.scope,
                  processor.algorithm.slot,
                  processor.algorithm.name,
                  processor.algorithm.revision,
                ],
        ),
      ),
      reason: null,
    );
  }

  _TargetProof? resolve(PagePiece tile) {
    if (!supports(tile) ||
        !store._monitorForeground ||
        store.transportError.isNotEmpty) {
      return null;
    }
    final profile = _forTile(tile)!, engine = store.engine;
    final owner = store._musicianOwner, bus = store._musicianBus(tile.mix);
    final source = engine.strips.where((s) => s.key == tile.strip).singleOrNull;
    if (owner == null || bus == null || source == null) return null;
    if (profile.isMain) return _resolveMain(profile, source, owner, bus.id);

    // A tile may refer to either side. All three layers (route metadata,
    // control scope and the eventual desk capture) must agree on ordering.
    final outputs = store._mixMembers(tile.mix);
    final fields = <String>[], slots = <int>{};
    for (final key in outputs) {
      final route = store._routes[key];
      if (!profile.destinations.contains(key) ||
          route == null ||
          route.target != key ||
          route.master != null ||
          !slots.add(route.slot) ||
          !listEquals(outputs, store._mixMembers(key)) ||
          !store._mixMemberAvailable(key)) {
        return null;
      }
      fields.add(route.level);
    }
    if (!outputs.contains(tile.mix)) return null;
    final field = fields[outputs.indexOf(tile.mix)];
    final scope = store._inputScope(source.ch, field);
    // Without a review of its own a send is one plain setting for each side
    // of the mix. The capture reads all of them from the mixer.
    final reviewed = _reviewed;
    if (scope == null ||
        !scope.members.contains(source.ch) ||
        scope.members.length > 1 && !profile.shared ||
        (reviewed
            ? !scope.native ||
                  scope.generation == null ||
                  scope.revision == null ||
                  !listEquals(scope.fields, fields) ||
                  scope.paired != (outputs.length > 1)
            : scope.native || !listEquals(scope.fields, [field]))) {
      return null;
    }

    final pair = engine.stereoPairs
        .where(
          (p) =>
              p.contains(source.ch) &&
              (reviewed || store._stripParamApplies(p.first, 'link')),
        )
        .firstOrNull;
    final routed = mixerProviderPolicy(engine.driver)
        .monitorRouteField(source.key);
    final route = routed == null
        ? null
        : _route(source.ch, source.key, routed).route;
    if (routed != null &&
        (route == null || pair != null || scope.members.length != 1)) {
      return null;
    }
    if (pair != null) {
      final linked = scope.members.length > 1;
      if (linked && !listEquals(pair, scope.members) ||
          pair.any(
            (ch) =>
                !engine.valueKnown(ch, 'link') ||
                engine.params[ch]?['link'] != linked ||
                reviewed &&
                    store._presetVerifiedFields[ch]?.contains('link') != true ||
                ps.isPending(store._maps, ch, 'link'),
          )) {
        return null;
      }
    }
    double? db;
    final strips = <String>[];
    for (final ch in scope.members) {
      final input = engine.strips.where((s) => s.ch == ch).singleOrNull;
      if (input == null ||
          !profile.sources.contains(input.key) ||
          !store._musicianSource(input, tile.mix, mute: false) ||
          const [
            'source',
            'mute',
            'name',
            'link',
          ].any((id) => ps.isPending(store._maps, ch, id))) {
        return null;
      }
      strips.add(input.key);
      for (final id in fields) {
        final leg = store._inputScope(ch, id);
        final value = SendReceipt.number(store._maps.confirmed[ch]?[id]);
        final level = value == null ? null : profile.reading(value);
        if (leg == null ||
            leg.native != reviewed ||
            leg.generation != scope.generation ||
            leg.revision != scope.revision ||
            !listEquals(leg.fields, reviewed ? fields : [id]) ||
            !listEquals(leg.members, scope.members) ||
            !engine.valueKnown(ch, id) ||
            reviewed &&
                store._presetVerifiedFields[ch]?.contains(id) != true ||
            store._mixRange(ch, id) == null ||
            ps.isPending(store._maps, ch, id) ||
            level == null ||
            SendReceipt.number(engine.params[ch]?[id]) != value ||
            db != null && !profile.same(level, db)) {
          return null;
        }
        db ??= level;
      }
    }
    if (db == null || strips.toSet().length != strips.length) return null;
    return (
      route: route,
      binding: (
        owner: owner,
        bus: bus.id,
        channel: source.ch,
        field: field,
        target: tile.mix,
        links: jsonEncode([
          strips,
          scope.members,
          fields,
          outputs,
          scope.generation,
          scope.revision,
          if (route != null) route.guard,
        ]),
      ),
      strips: strips,
      outputs: outputs,
      fields: fields,
      db: db,
    );
  }

  // The linked-control descriptor can mark one half of a stereo pair as
  // independent. Main captures deliberately require either no link or a
  // complete shared fader and mute, matching the engine review.
  _TargetProof? _resolveMain(
    MusicianTargetProfile profile,
    Strip source,
    Object owner,
    String bus,
  ) {
    final engine = store.engine;
    final scope = store._inputScope(source.ch, 'fader');
    if (scope == null ||
        !scope.native ||
        !scope.members.contains(source.ch) ||
        scope.members.length > 2 ||
        scope.fields.singleOrNull != 'fader') {
      return null;
    }
    final linked = scope.members.length == 2;
    if (linked &&
        (!profile.shared ||
            scope.generation == null ||
            scope.revision == null)) {
      return null;
    }
    final pair = engine.stereoPairs
        .where((p) => p.contains(source.ch))
        .firstOrNull;
    if (linked && !listEquals(scope.members, pair) ||
        pair != null &&
            pair.any(
              (ch) =>
                  !engine.valueKnown(ch, 'link') ||
                  engine.params[ch]?['link'] != linked ||
                  store._presetVerifiedFields[ch]?.contains('link') != true ||
                  ps.isPending(store._maps, ch, 'link'),
            )) {
      return null;
    }
    final keys = <String>[];
    MusicianDetent? level;
    bool? mute;
    for (final ch in scope.members) {
      final input = engine.strips.where((s) => s.ch == ch).singleOrNull;
      if (input == null ||
          !profile.sources.contains(input.key) ||
          store._presetFamily(ch)?['kind'] != 'in' ||
          (engine.valueKnown(ch, 'lr_assign') &&
              engine.params[ch]?['lr_assign'] != true) ||
          !store._musicianSource(input, 'main', mute: false) ||
          const [
            'fader',
            'mute',
            'name',
            'pan',
            'lr_assign',
            'source',
            'link',
          ].any((id) => ps.isPending(store._maps, ch, id))) {
        return null;
      }
      for (final field in const ['fader', 'mute']) {
        final leg = store._inputScope(ch, field);
        if (leg == null ||
            !leg.native ||
            leg.fields.singleOrNull != field ||
            leg.generation != scope.generation ||
            leg.revision != scope.revision ||
            !listEquals(leg.members, scope.members) ||
            !engine.valueKnown(ch, field) ||
            store._presetVerifiedFields[ch]?.contains(field) != true) {
          return null;
        }
      }
      final current = profile.mainReading(store._confirmedFader[ch]);
      final muted = store._confirmedMute[ch];
      if (current == null ||
          muted == null ||
          profile.mainReading(store._maps.confirmed[ch]?['fader']) != current ||
          profile.mainReading(engine.params[ch]?['fader']) != current ||
          input.muted != muted ||
          level != null && level != current ||
          mute != null && mute != muted) {
        return null;
      }
      keys.add(input.key);
      level = current;
      mute = muted;
    }
    if (level == null || keys.toSet().length != keys.length) return null;
    final destination = profile.destinations.single;
    return (
      route: null,
      binding: (
        owner: owner,
        bus: bus,
        channel: source.ch,
        field: 'fader',
        target: destination,
        links: jsonEncode([
          keys,
          scope.members,
          scope.generation,
          scope.revision,
        ]),
      ),
      strips: keys,
      outputs: [destination],
      fields: const ['fader'],
      db: level.db,
    );
  }

  ValueListenable<MusicianTargetLevel?> note(PagePiece tile) {
    final entry = _notes.putIfAbsent((
      tile.strip,
      tile.mix,
    ), () => (tile, _TargetNote(_level(tile))));
    if (!entry.$2.observed) entry.$2.value = _level(tile);
    return entry.$2;
  }

  // Wire limits and native positions use float32, including policy values
  // decoded from a short decimal representation.
  // The role limit is for the main mix. Sends use the full range.
  double ceiling({required bool main}) {
    final policy = store.engine.clientPolicy;
    if (policy == null) return 1;
    if (policy.waiting) return -1;
    if (!main) return 1;
    if (!policy.allowMainFaders) return -1;
    return SendReceipt.number(policy.maxFader) ?? -1;
  }

  MusicianTargetLevel? _level(PagePiece tile) {
    final pending = _gestures
        .where((g) => g.released && g.covers(tile))
        .firstOrNull;
    final proof = pending?.proof ?? resolve(tile);
    final profile = _forTile(tile);
    if (proof == null || profile == null || !supports(tile)) return null;
    final level = profile.at(proof.db);
    if (level == null) return null;
    final limit = ceiling(main: profile.isMain);
    return (
      position: level.position,
      db: proof.db,
      silent: proof.db == profile.offDb,
      pending: pending != null,
      profile: profile,
      higher: profile.adjacent(proof.db, true, limit),
      lower: profile.adjacent(proof.db, false, limit),
    );
  }

  void sync() {
    if (_disposed) return;
    for (final (tile, note) in _notes.values.toList()) {
      if (note.observed) note.value = _level(tile);
    }
  }

  _TargetGesture? begin(PagePiece tile, bool Function() current) {
    final proof = resolve(tile);
    if (proof == null || !current() || _gestures.any((g) => g.covers(tile))) {
      return null;
    }
    final gesture = _TargetGesture(
      this,
      tile,
      proof,
      store._mixScope!,
      current,
    );
    _gestures.add(gesture);
    gesture.start();
    return gesture;
  }

  // The provider accepts one monitor request at a time. Revalidate after
  // waiting for earlier fingers, and again at the final command boundary.
  Future<Map<String, dynamic>> _send(
    String operation,
    bool Function() valid, {
    _TargetGesture? gesture,
    double? offset,
    int? tick,
  }) async {
    final previous = _lane, done = Completer<void>();
    _lane = done.future;
    try {
      await previous;
      final scope = store._mixScope;
      if (_disposed ||
          scope == null ||
          !store._monitorForeground ||
          store._groupRequest != null ||
          !valid()) {
        return const {};
      }
      final id = store._nextGroupRequest();
      final payload = jsonEncode({
        'cmd': 'monitor_group',
        'request_id': id,
        'operation': operation,
        'driver': scope.driver,
        'epoch': scope.epoch,
        if (gesture != null) ...{
          'destination': gesture.tile.mix,
          'strips': gesture.proof.strips,
          if (offset != null || tick != null) 'capture_id': gesture.permit,
          'offset_db': ?offset,
          'tick': ?tick,
        },
      });
      final request = _request = _MixRequest(
        scope,
        id,
        operation,
        payload,
        store._nowMs() + 20000,
      );
      _guard = valid;
      unawaited(
        store._command(scope.client, payload).catchError((Object _) {
          if (!request.done.isCompleted) request.done.complete(const {});
        }),
      );
      if (offset != null || tick != null) gesture!.dispatched = true;
      return await request.done.future;
    } finally {
      _request = null;
      _guard = null;
      done.complete();
    }
  }

  bool allowed(Map command) {
    final request = _request;
    return request != null &&
        !request.done.isCompleted &&
        !_disposed &&
        store._monitorForeground &&
        request.scope == store._mixScope &&
        request.payload == jsonEncode(command) &&
        _guard?.call() == true;
  }

  bool receive(Map<String, dynamic> frame) {
    final request = _request;
    if (request == null ||
        request.done.isCompleted ||
        frame['request_id'] != request.id ||
        frame['epoch'] is! int ||
        frame['epoch'] != request.scope.epoch ||
        frame['driver'] != request.scope.driver ||
        frame['operation'] != request.operation) {
      return false;
    }
    final result = frame['result'];
    request.done.complete(
      result is Map<String, dynamic> && store._nowMs() < request.deadline
          ? result
          : const {},
    );
    return true;
  }

  void poll(double now) {
    final request = _request;
    if (request != null &&
        !request.done.isCompleted &&
        (now >= request.deadline ||
            request.scope.session != store.engine.session ||
            request.scope.epoch != store.engine.syncEpoch)) {
      request.done.complete(const {});
    }
    // On reconnect, channel metadata may be available before the provider
    // finishes its first read. Retry only the profile, never a gesture.
    if (_inspecting == null &&
        store._monitorForeground &&
        store.transportError.isEmpty &&
        store._groupRequest == null &&
        _notes.values.any((entry) => entry.$2.observed)) {
      final owner = context;
      if (owner != null &&
          (owner != _owner ||
              (_incomplete && _attempts < 3 && now >= _nextRead))) {
        unawaited(inspect());
      }
    }
    observe();
  }

  void observe() {
    if (_gestures.isEmpty) return;
    for (final gesture in _gestures.toList()) {
      if (!gesture.valid()) {
        gesture.cancel();
      } else {
        gesture.checkEcho();
      }
    }
  }

  void interrupt() {
    for (final gesture in _gestures.toList()) {
      gesture.cancel();
    }
  }

  void dispose() {
    _disposed = true;
    interrupt();
    final request = _request;
    if (request != null && !request.done.isCompleted) {
      request.done.complete(const {});
    }
    for (final (_, note) in _notes.values) {
      note.dispose();
    }
    _notes.clear();
  }
}

typedef _LevelCapture = ({
  MusicianTargetCapture? send,
  MusicianMainCapture? main,
});

final class _TargetGesture implements MusicianTargetGesture {
  final _MusicianTargets targets;
  final PagePiece tile;
  final _TargetProof proof;
  final _MixScope scope;
  final bool Function() current;
  _TargetGesture(this.targets, this.tile, this.proof, this.scope, this.current);

  AppStore get store => targets.store;
  late final Future<_LevelCapture?> _capture;
  late final MusicianTargetProfile _profile;
  String? _failure;
  String get _check =>
      _failure ??
      (_profile.isMain
          ? 'Check Main'
          : proof.route?.processor != null
          ? 'Check FX return'
          : 'Check send');

  void _failureReason(Map result) {
    final effect = proof.route?.processor != null;
    if (!effect && targets._reviewed) return;
    if (result['status'] == 'uncertain') {
      _failure = effect ? 'Check return level' : 'Check send';
      return;
    }
    final message = result['message'];
    if (result['status'] != 'rejected' || message is! String) return;
    final reason = plainMessage(message).split('. ').first.trim();
    if (reason.isNotEmpty &&
        reason.length <= 60 &&
        !reason.contains(RegExp(r'[/\x00-\x1f]'))) {
      _failure = reason;
    }
  }

  late final Object _metadata;
  final _witnesses = <(int, String), Object>{};
  String? permit;
  double? _deadline, _position, _expected;
  Completer<void>? _echo;
  bool released = false, dispatched = false, _cancelled = false;

  bool covers(PagePiece other) =>
      proof.outputs.contains(other.mix) && proof.strips.contains(other.strip);

  bool valid({bool atDispatch = false}) {
    if (_cancelled ||
        !store._monitorForeground ||
        store._mixScope != scope ||
        !current() ||
        !targets.supports(tile) ||
        !identical(_profile, targets._forTile(tile)) ||
        !identical(store.engine.parameterMetadata, _metadata) ||
        store.transportError.isNotEmpty) {
      return false;
    }
    final route = proof.route;
    if (route != null &&
        targets._route(route.ch, route.key, route.field).route != route) {
      return false;
    }
    for (final MapEntry(key: (ch, id), :value) in _witnesses.entries) {
      if (ps.isPending(store._maps, ch, id) || value != _witness(ch, id)) {
        return false;
      }
    }
    // Normal param echoes can arrive one leg at a time before a receipt.
    if (dispatched && !atDispatch) {
      // Readbacks can arrive separately. Keep lock checks active even
      // while the two sides of a paired bus temporarily disagree.
      return _profile.isMain ||
          proof.strips.every(store._mixMemberAvailable) &&
              proof.outputs.every(store._mixMemberAvailable);
    }
    if (_deadline != null && store._nowMs() >= _deadline!) return false;
    return _isAt(proof.db);
  }

  bool _isAt(double db) {
    final live = targets.resolve(tile);
    return live != null &&
        live.binding == proof.binding &&
        _profile.same(live.db, db);
  }

  bool _allowed(double pos) => pos >= 0 && pos <= targets.ceiling(main: _profile.isMain);

  (bool, bool, Object?) _witness(int ch, String id) => (
    store.engine.valueKnown(ch, id),
    store._presetVerifiedFields[ch]?.contains(id) == true,
    switch (id) {
      'mute' => store._confirmedMute[ch],
      'fader' => store._confirmedFader[ch],
      'name' => store.engine.strips.where((s) => s.ch == ch).singleOrNull?.name,
      _ => store.engine.params[ch]?[id],
    },
  );

  void start() {
    final engine = store.engine;
    _metadata = engine.parameterMetadata;
    _profile = targets._forTile(tile)!;
    // A different tap can leave the level editable. Pin the observed
    // provider dependencies as well as the identity of each source.
    for (final input in engine.strips.where(
      (s) => proof.strips.contains(s.key),
    )) {
      final ch = input.ch;
      void pin(String id) => _witnesses[(ch, id)] = _witness(ch, id);
      for (final id in const ['source', 'mute', 'name']) {
        pin(id);
      }
      if (proof.route case final route?) pin(route.field);
      if (_profile.isMain) {
        pin('pan');
        pin('lr_assign');
        pin('link');
      }
      for (final field in proof.fields) {
        parameterPresentation(engine.parameterMetadata[field], (leaf) {
          if (!proof.fields.contains(leaf)) pin(leaf);
          return store._sendParamValue(ch, leaf);
        });
      }
    }
    for (final output in engine.strips.where(
      (s) => proof.outputs.contains(s.key),
    )) {
      for (final id in const ['name', 'mute', 'fader']) {
        _witnesses[(output.ch, id)] = _witness(output.ch, id);
      }
    }
    _capture = _read();
  }

  // A queued capture may start after a peer repatches the input. Fresh
  // hardware identity must agree with every known local observation before
  // this gesture can accept the new permit, even for an unchanged level.
  bool _matchesIdentity(Map result) {
    final target = result['target'], capture = result['capture'];
    if (target is! Map || capture is! Map) return false;
    final identities = target['identity'], members = capture['members'];
    if (identities is! Map ||
        members is! List ||
        members.length != proof.strips.length) {
      return false;
    }
    final inputs = identities['inputs'], outputs = identities['outputs'];
    if (inputs is! List ||
        inputs.length != members.length ||
        outputs is! List ||
        outputs.length != proof.outputs.length) {
      return false;
    }
    final engine = store.engine;
    Strip? strip(String key) =>
        engine.strips.where((s) => s.key == key).singleOrNull;
    bool matches(Strip s, String id, Object? expected) {
      final ch = s.ch;
      if (ps.isPending(store._maps, ch, id)) return false;
      final sample = _witness(ch, id);
      _witnesses.putIfAbsent((ch, id), () => sample);
      if (!sample.$1) return true;
      final observed = sample.$3;
      if (observed is num && expected is num) {
        final now = SendReceipt.number(observed);
        final read = SendReceipt.number(expected);
        // An edit is known as it was made, and read as the mixer took it.
        return now != null &&
            read != null &&
            (now == read || !targets._reviewed && (now - read).abs() < .002);
      }
      return observed != null && observed == expected;
    }

    for (final (i, key) in proof.strips.indexed) {
      final s = strip(key), member = members[i], input = inputs[i];
      if (s == null ||
          member is! Map ||
          input is! Map ||
          member['key'] != key ||
          input['key'] != key ||
          member['name'] is! String ||
          member['muted'] is! bool ||
          input['source'] is! String ||
          (input['source'] as String).isEmpty ||
          !matches(s, 'name', member['name']) ||
          !matches(s, 'mute', member['muted'])) {
        return false;
      }
      final values = input['params'];
      if (values is! Map || values.isEmpty || values.length > 64) return false;
      final route = proof.route, row = input['route'];
      final expected = route?.processor, processor = input['processor'];
      if (expected == null) {
        if (processor != null) return false;
      } else if (processor is! Map ||
          processor['target'] != expected.target ||
          processor['name'] != expected.algorithm.name ||
          processor['generation'] is! int ||
          processor['generation'] != expected.algorithm.generation ||
          processor['revision'] is! int ||
          processor['revision'] != expected.revision) {
        return false;
      }
      if (route == null) {
        if (row != null || !matches(s, 'source', input['source'])) return false;
      } else if (row is! Map ||
          row['target'] != route.target ||
          row['generation'] is! int ||
          row['generation'] != route.generation ||
          row['revision'] is! int ||
          row['revision'] != route.revision ||
          SendReceipt.number(values[route.field]) != route.observed) {
        return false;
      }
      for (final entry in values.entries) {
        final id = entry.key, value = entry.value;
        if (id is! String ||
            id.isEmpty ||
            proof.fields.contains(id) ||
            (value is! bool && SendReceipt.number(value) == null) ||
            !matches(s, id, value)) {
          return false;
        }
      }
    }
    for (final (i, key) in proof.outputs.indexed) {
      final s = strip(key), output = outputs[i];
      if (s == null ||
          output is! Map ||
          output['key'] != key ||
          output['name'] is! String ||
          output['muted'] is! bool) {
        return false;
      }
      final pos = SendReceipt.number(output['position']);
      if (pos == null ||
          pos < 0 ||
          pos > 1 ||
          !matches(s, 'name', output['name']) ||
          !matches(s, 'mute', output['muted']) ||
          !matches(s, 'fader', pos)) {
        return false;
      }
    }
    return true;
  }

  bool _matchesMain(MusicianMainMember member) {
    final strip = store.engine.strips
        .where((s) => s.key == member.key)
        .singleOrNull;
    return strip != null &&
        store._layerIdentityMatches(strip, member.name, member.source) &&
        store._confirmedMute[strip.ch] == member.muted;
  }

  Future<_LevelCapture?> _read() async {
    final started = store._nowMs();
    final result = await targets._send(
      _profile.isMain ? 'main_capture' : 'target_capture',
      valid,
      gesture: this,
    );
    _failureReason(result);
    final id = result['capture_id'], lifetime = result['valid_for_ms'];
    if (id is! String || id.isEmpty || id.length > 128) return null;
    permit = id;
    final law = lawForDriver(scope.driver);
    if (lifetime is int && lifetime > 0) _deadline = started + lifetime;
    if (_profile.isMain) {
      if (_deadline != null && valid() && result['status'] == 'captured') {
        final main = MusicianMainCapture.read(
          result: result,
          profile: _profile,
          strips: proof.strips,
          db: proof.db,
          ceiling: targets.ceiling(main: true),
        );
        if (main != null && main.members.every(_matchesMain)) {
          return (send: null, main: main);
        }
      }
    } else if (law != null &&
        _deadline != null &&
        valid() &&
        _matchesIdentity(result)) {
      final capture = MusicianTargetCapture.parse(
        result: result,
        profile: _profile,
        law: law,
        destination: tile.mix,
        outputs: proof.outputs,
        strips: proof.strips,
        fields: proof.fields,
        db: proof.db,
        allowed: _allowed,
      );
      if (capture != null) return (send: capture, main: null);
    }
    _revoke();
    return null;
  }

  @override
  bool offer(double position) {
    if (_cancelled || released) return false;
    _position = null;
    if (!position.isFinite || position < 0 || position > 1) return false;
    final native = _profile.nearest(position).position;
    if (!_allowed(native)) return false;
    _position = native;
    return true;
  }

  @override
  Future<String?> release() async {
    if (released || _cancelled) return _check;
    released = true;
    targets.sync();
    try {
      final position = _position;
      if (position == null || !valid()) return _check;
      final capture = await _capture;
      if (capture == null || permit == null || !valid()) return _check;
      final choice = _profile.nearest(position);
      if (_profile.anyLevel && _profile.same(proof.db, choice.db)) return null;
      final point = capture.send?.at(position);
      final offset = point?.offset;
      final tick = capture.main?.tick(choice);
      if (!_allowed(choice.position) ||
          choice.position != position ||
          (_profile.isMain ? tick == null : offset == null)) {
        return 'Level unavailable';
      }
      if (proof.db == choice.db) return null;
      final result = await targets._send(
        'move',
        () =>
            permit != null &&
            valid(atDispatch: true) &&
            _allowed(choice.position),
        gesture: this,
        offset: offset,
        tick: tick,
      );
      _failureReason(result);
      if (!valid() ||
          !dispatched ||
          result['status'] != 'verified' ||
          capture.main?.confirmed(result, choice) == false) {
        return _check;
      }
      final receipt = SendReceipt();
      for (final key in proof.strips) {
        for (final field in proof.fields) {
          receipt.expect(
            (key, field),
            (proof.strips.first, proof.fields.first),
            _profile.isMain ? choice.position : point!.native,
          );
        }
      }
      if (!receipt.matches(result['progress'], complete: true, changes: 1)) {
        return _check;
      }
      // A targeted reply may precede broadcast Param frames on remote
      // sessions. Wait on the shell poll, never manufacture an echo.
      permit = null;
      _expected = choice.db;
      _deadline = store._nowMs() + ps.confirmTimeoutMs;
      _echo = Completer<void>();
      checkEcho();
      await _echo!.future;
      return valid() && _matched() ? null : _check;
    } finally {
      if (!dispatched) _revoke();
      permit = null;
      _cancelled = true;
      targets._gestures.remove(this);
      targets.sync();
    }
  }

  bool _matched() {
    final expected = _expected;
    return expected != null && _isAt(expected);
  }

  void checkEcho() {
    final echo = _echo;
    if (echo != null &&
        !echo.isCompleted &&
        (_cancelled || store._nowMs() >= _deadline! || _matched())) {
      echo.complete();
    }
  }

  void _revoke() {
    final id = permit;
    permit = null;
    if (id != null) store._cancelMonitorCapture(scope, id);
  }

  @override
  void cancel() {
    if (_cancelled) return;
    _cancelled = true;
    checkEcho();
    _revoke();
    targets._gestures.remove(this);
    if (released) targets.sync();
  }
}
