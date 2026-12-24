part of 'app_store.dart';

abstract interface class _AppStoreGainContract
    implements GainCompensationStore {
  void _pollGain();
  void _observeGain();
  void _interruptGain();
  bool _receiveGain(Map<String, dynamic> frame);
  bool _gainCommandAllowed(Map command);
}

typedef _GainScope = ({
  String client,
  String writer,
  String driver,
  String address,
  int? host,
  int epoch,
  int session,
  int access,
  int revision,
});

typedef _GainInput = ({
  _GainScope scope,
  int channel,
  String key,
  String source,
  GainEligibility caps,
  String label,
  double level,
  Object? head,
  ParameterStep? step,
  String? blocked,
  ({int generation, int revision})? control,
});

typedef _GainRequest = ({
  _GainScope scope,
  String? key,
  String? selector,
  String operation,
  String id,
  String payload,
  int started,
  int until,
});

/// The private permit belongs to a single attached writer. Button visibility
/// only uses provider metadata and confirmed observations. Opening the review
/// is the first operation that asks the mixer to inspect the live signal path.
mixin _AppStoreGain on _AppStoreContext, _AppStoreAccess, _AppStoreMixCopy {
  final _gain = ValueNotifier<GainReview?>(null);
  final _gainClock = Stopwatch()..start();
  final _abandonedGain = <String, _GainRequest>{};
  int _gainSequence = 0, _gainRevision = 0, _gainUntil = 0;
  bool _gainForeground = true, _gainOpen = false, _gainDisposed = false;
  _GainScope? _gainInspected;
  List<GainEligibility> _gainOptions = const [];
  _GainInput? _gainOwner;
  _GainRequest? _gainRequest;
  String? _gainPermit;
  bool _gainAll = false;

  @override
  ValueListenable<GainReview?> get gainReview => _gain;

  int? get _gainHost => switch (_api) {
    final SessionEngineApi transport => transport.polledSession,
    _ => null,
  };

  // Relay counters can start over on another server. Local access changes
  // and a UI Stop preserve the writer's right to learn its actual outcome.
  bool _sameGainHost(_GainScope scope) =>
      scope.client == _clientId &&
      scope.host == _gainHost &&
      scope.writer == engine.clientId &&
      scope.driver == engine.driver &&
      scope.address == engine.linkIp &&
      scope.epoch == engine.syncEpoch;

  _GainScope? get _gainScope {
    final epoch = engine.syncEpoch;
    final prefs = PrefsService.instance;
    if (_gainDisposed ||
        !_gainForeground ||
        !prefs.loaded ||
        prefs.accessSaving ||
        !engine.connected ||
        engine.linkState != 'connected' ||
        !engine.capsReady ||
        epoch == null ||
        engine.clientId.isEmpty ||
        engine.driver.isEmpty ||
        _clientId.isEmpty) {
      return null;
    }
    return (
      client: _clientId,
      writer: engine.clientId,
      driver: engine.driver,
      address: engine.linkIp,
      host: _gainHost,
      epoch: epoch,
      session: engine.session,
      access: controlAccessEpoch,
      revision: _gainRevision,
    );
  }

  bool _gainObserved(int ch, String field) =>
      engine.valueKnown(ch, field) &&
      _presetVerifiedFields[ch]?.contains(field) == true &&
      !ps.isPending(_maps, ch, field);

  ({int generation, int revision})? _gainControl(
    GainSourceControl? required,
    int epoch,
  ) {
    if (required == null || _destinationHasPending(required.target)) {
      return null;
    }
    final row = engine.destinationControls
        .where(
          (row) =>
              row.target == required.target &&
              row.surface == required.surface &&
              row.id == required.id,
        )
        .singleOrNull;
    if (row == null ||
        row.epoch != epoch ||
        row.generation == null ||
        row.revision == null ||
        row.authority != 'verified' ||
        !row.available ||
        !row.allowsValue(required.value) ||
        row.value != required.value) {
      return null;
    }
    return (generation: row.generation!, revision: row.revision!);
  }

  _GainInput? get _gainInput {
    final scope = _gainScope;
    if (_gainOptions.isEmpty || scope == null || _gainInspected != scope) {
      return null;
    }
    final ch = _channel;
    final strip = engine.strips.where((s) => s.ch == ch).singleOrNull;
    final params = engine.params[ch];
    // A matching stored source alone is insufficient. Resolve exactly one
    // offered control from the observed active source, before access checks.
    final caps = _gainOptions
        .where((option) => option.sources.contains(params?[option.sourceField]))
        .singleOrNull;
    if (caps == null ||
        strip == null ||
        !caps.targets.contains(strip.key) ||
        !_mixMemberAvailable(strip.key) ||
        !engine.supportedParams.containsAll([caps.field, caps.sourceField]) ||
        !_accessParamAllowed(ch, caps.field) ||
        _presetEditingBlocked(ch, caps.field) ||
        !_gainObserved(ch, caps.sourceField) ||
        !_gainObserved(ch, caps.field)) {
      return null;
    }
    final source = params?[caps.sourceField], level = params?[caps.field];
    if (source is! String || level is! num || !level.isFinite) return null;

    final policy = mixerProviderPolicy(engine.driver);
    final profile = policy.compensatedInput(caps.field, caps.selector);
    if (profile == null) return null;
    String? blocked;
    Object? head;
    ParameterStep? step;
    if (profile.independentHead) {
      final leaf = policy.preampStateLeaf;
      final observed = preampScope;
      final meta = paramMetadata(caps.field);
      step = parameterStep(meta);
      if (leaf == null ||
          !_gainObserved(ch, leaf) ||
          observed == null ||
          observed.source != source ||
          observed.gain != level) {
        blocked = 'Check input gain';
      } else if (!observed.gainIndependent || observed.linked) {
        blocked = 'Shared input';
      } else if (profile.phantomOff &&
          (preampPhantomAvailable != true ||
              !_gainObserved(ch, 'phantom') ||
              observed.phantom != false)) {
        blocked = observed.phantom == true ? '48 V active' : 'Check 48 V';
      } else if (!observed.editable ||
          !supports(caps.field) ||
          meta?['kind'] != 'float' ||
          meta?['hidden'] == true ||
          meta?['available'] == false ||
          meta?['read_only'] == true ||
          step == null ||
          step.resolve(level.toDouble()) != level) {
        blocked = 'Gain unavailable';
      } else {
        head = observed.context;
      }
    }
    return (
      scope: scope,
      channel: ch,
      key: strip.key,
      source: source,
      caps: caps,
      label: profile.label,
      level: level.toDouble(),
      head: head,
      step: step,
      blocked: blocked,
      control: _gainControl(caps.sourceControl, scope.epoch),
    );
  }

  @override
  String? get gainInputField => _gainInput?.caps.field;

  @override
  GainCompensationStore? get gainCompensation =>
      _gainInput != null ? this : null;

  String _gainDestination(List<String> members) {
    return members
        .map((key) {
          final name = engine.strips
              .where((s) => s.key == key)
              .singleOrNull
              ?.name
              .trim();
          return name == null || name.isEmpty ? _mixLabel(key) : name;
        })
        .toSet()
        .join(' / ');
  }

  /// Validate only the provider's actual slots and paired monitor membership.
  /// Earlier steps may already have changed. Their echoes cannot authorize
  /// later writes or replace the correlated terminal result.
  String? _gainBlocked(
    _GainInput input,
    GainPlan? plan, {
    bool moving = false,
  }) {
    final current = _gainInput;
    if (current == null ||
        input.scope != current.scope ||
        input.channel != current.channel ||
        input.key != current.key ||
        input.caps != current.caps ||
        input.source != current.source ||
        (!moving && input.level != current.level)) {
      return 'Input changed';
    }
    if (current.blocked != null) return current.blocked;
    if (input.head != current.head || input.step != current.step) {
      return 'Input changed';
    }
    if (moving && input.head != null && current.level != input.level) {
      final delta = _gain.value?.deltaDb;
      if (delta == null || current.level != input.level + delta) {
        return 'Input level changed';
      }
    }
    final required = input.caps.sourceControl;
    if (required != null) {
      if (current.control == null) return required.reason;
      if (input.control != current.control) return 'Source setting changed';
    }
    if (plan == null) return null;
    if (input.source != plan.source ||
        input.caps.field != plan.field ||
        input.level != plan.inputDb) {
      return 'Input changed';
    }
    final step = input.step;
    if (step != null &&
        plan.deltasDb.any(
          (d) => step.resolve(input.level + d) != input.level + d,
        )) {
      return 'Gain step unavailable';
    }
    if (plan.monitors.length > 1 && (!_gainAll || !input.caps.allMonitors)) {
      return 'Mix changed';
    }
    final routes = _routes;
    for (final monitor in plan.monitors) {
      if (!_hasFaderLaw ||
          monitor.members.contains(input.key) ||
          !listEquals(_mixMembers(monitor.destination), monitor.members)) {
        return 'Monitor link changed';
      }
      for (final (i, member) in monitor.members.indexed) {
        final route = routes[member], field = monitor.sendFields[i];
        if (route == null ||
            route.target != member ||
            route.level != field ||
            !engine.supportedParams.contains(field)) {
          return 'Monitor route changed';
        }
        if (!_mixMemberAvailable(member) ||
            !_accessParamAllowed(input.channel, field, active: i == 0) ||
            _presetEditingBlocked(input.channel, field)) {
          return 'Monitor locked';
        }
        if (!moving &&
            (!_gainObserved(input.channel, field) ||
                engine.params[input.channel]?[field] != monitor.sendDb)) {
          return 'Check monitor levels';
        }
      }
    }
    return null;
  }

  @override
  bool openGainReview({bool allMonitors = false}) {
    final input = _gainInput;
    if (input == null || _gainOpen) return false;
    final prior = _gain.value;
    if (prior != null &&
        (prior.inFlight ||
            prior.phase == GainPhase.interrupted ||
            prior.phase == GainPhase.uncertain) &&
        _gainOwner?.scope == input.scope &&
        _gainOwner?.caps == input.caps &&
        _gainOwner?.source == input.source &&
        prior.key == input.key) {
      if (!allMonitors && (prior.plan?.monitors.length ?? 0) > 1) {
        return false;
      }
      _gainOpen = true;
      return true;
    }
    if (_gainRequest != null || prior?.inFlight == true) return false;
    _gainOpen = true;
    _gainOwner = input;
    _gainAll = allMonitors && input.caps.allMonitors;
    final reason = _gainBlocked(input, null);
    if (reason != null) {
      _gain.value = GainReview(input.key, GainPhase.refused, message: reason);
      return true;
    }
    _gain.value = GainReview(input.key, GainPhase.reading);
    _sendGain(input.scope, 'preview', input: input);
    return true;
  }

  @override
  void refreshGainReview(GainReview view) {
    if (_gainDisposed ||
        !_gainOpen ||
        !identical(view, _gain.value) ||
        (view.phase != GainPhase.stale && view.phase != GainPhase.refused)) {
      return;
    }
    final owner = _gainOwner, input = _gainInput;
    if (owner == null ||
        input == null ||
        owner.scope != input.scope ||
        owner.key != input.key ||
        owner.channel != input.channel ||
        owner.caps != input.caps ||
        owner.source != input.source ||
        _gainRequest != null) {
      _gain.value = GainReview(
        view.key,
        GainPhase.refused,
        message: 'Reopen this input',
      );
      return;
    }
    final all = _gainAll;
    closeGainReview();
    openGainReview(allMonitors: all);
  }

  @override
  void applyGainReview(GainReview view, double deltaDb) {
    final input = _gainOwner, plan = view.plan;
    if (_gainDisposed ||
        !_gainOpen ||
        input == null ||
        _gainRequest != null ||
        !identical(view, _gain.value) ||
        !view.canApply ||
        plan == null ||
        !plan.deltasDb.contains(deltaDb)) {
      return;
    }
    final reason = _gainBlocked(input, plan);
    if (_gainPermit == null ||
        _gainClock.elapsedMilliseconds >= _gainUntil ||
        reason != null) {
      _stopGain(reason ?? 'Review expired');
      return;
    }
    _gain.value = GainReview(
      input.key,
      GainPhase.applying,
      plan: plan,
      deltaDb: deltaDb,
    );
    _sendGain(input.scope, 'apply', input: input, delta: deltaDb);
  }

  @override
  void stopGainReview(GainReview view) {
    if (identical(view, _gain.value) && view.phase == GainPhase.applying) {
      _stopGain('Stopping');
    }
  }

  @override
  void closeGainReview() {
    if (_gainDisposed || !_gainOpen) return;
    _gainOpen = false;
    _stopGain('Review closed');
    if (_gain.value?.inFlight != true) {
      _gainOwner = null;
      _gain.value = null;
    }
  }

  /// Called before suspension even if no UI is currently visible.
  void gainVisibilityChanged(bool foreground) {
    if (_gainDisposed || _gainForeground == foreground) return;
    _gainForeground = foreground;
    if (!foreground) _interruptGain();
  }

  String _gainId() =>
      'gain-${DateTime.now().microsecondsSinceEpoch}-${++_gainSequence}';

  void _sendGain(
    _GainScope scope,
    String operation, {
    _GainInput? input,
    double? delta,
  }) {
    final key = input?.key, selector = input?.caps.selector;
    final id = _gainId(), started = _gainClock.elapsedMilliseconds;
    final payload = jsonEncode({
      'cmd': 'gain_compensation',
      'operation': operation,
      'request_id': id,
      'driver': scope.driver,
      'epoch': scope.epoch,
      'key': ?key,
      'field': ?selector,
      if (key != null && _gainAll) 'all_monitors': true,
      if (delta != null) ...{'preview_id': _gainPermit, 'delta_db': delta},
    });
    final multiple = (_gain.value?.plan?.monitors.length ?? 0) > 1;
    _gainRequest = (
      scope: scope,
      key: key,
      selector: selector,
      operation: operation,
      id: id,
      payload: payload,
      started: started,
      until:
          started +
          (operation != 'apply'
              ? 10000
              : multiple
              ? 45000
              : 20000),
    );
    unawaited(
      _command(scope.client, payload).catchError((Object _) {
        if (!_gainDisposed && _gainRequest?.id == id) _gainNoReply();
      }),
    );
  }

  @override
  bool _gainCommandAllowed(Map command) {
    final request = _gainRequest, owner = _gainOwner;
    if (request == null ||
        request.scope != _gainScope ||
        request.payload != jsonEncode(command)) {
      return false;
    }
    if (request.operation == 'capabilities') return true;
    final view = _gain.value;
    if (owner == null ||
        request.selector != owner.caps.selector ||
        view == null ||
        !_gainOpen ||
        _gainBlocked(owner, view.plan) != null) {
      return false;
    }
    if (request.operation == 'preview') return view.phase == GainPhase.reading;
    return request.operation == 'apply' &&
        view.phase == GainPhase.applying &&
        _gainPermit != null &&
        command['preview_id'] == _gainPermit &&
        command['delta_db'] == view.deltaDb &&
        view.plan?.deltasDb.contains(view.deltaDb) == true &&
        _gainClock.elapsedMilliseconds < _gainUntil;
  }

  // Revocation remains available after local access was withdrawn. Never
  // send it through a replacement transport or use its reply as readback.
  void _cancelGain(_GainScope scope, String key, String id, String? selector) {
    if (!_sameGainHost(scope)) return;
    unawaited(
      _api
          .cmd(
            scope.client,
            jsonEncode({
              'cmd': 'gain_compensation',
              'operation': 'cancel',
              'request_id': _gainId(),
              'driver': scope.driver,
              'epoch': scope.epoch,
              'key': key,
              'field': ?selector,
              'preview_id': id,
            }),
          )
          .catchError((Object _) {}),
    );
  }

  void _stopGain(String reason) {
    final owner = _gainOwner, view = _gain.value;
    if (owner == null || view == null) return;
    final token = _gainPermit;
    _gainPermit = null;
    if (token != null) {
      _cancelGain(owner.scope, owner.key, token, owner.caps.selector);
    }
    final request = _gainRequest;
    if (request?.operation == 'preview') {
      _abandonedGain[request!.id] = request;
      _gainRequest = null;
    }
    if (view.phase == GainPhase.applying) {
      _gain.value = GainReview(
        view.key,
        GainPhase.stopping,
        plan: view.plan,
        deltaDb: view.deltaDb,
        message: reason,
      );
    } else if (view.phase == GainPhase.reading ||
        view.phase == GainPhase.preview) {
      _gain.value = GainReview(
        view.key,
        GainPhase.stale,
        plan: view.plan,
        message: reason,
      );
    }
  }

  @override
  void _interruptGain() {
    if (_gainDisposed) return;
    _gainRevision++;
    _gainOptions = const [];
    _gainInspected = null;
    if (_gainRequest?.operation == 'capabilities') _gainRequest = null;
    _stopGain('Connection or access changed');
  }

  @override
  void _observeGain() {
    final view = _gain.value, input = _gainOwner;
    if (input == null ||
        view == null ||
        _gainDisposed ||
        !(view.canApply ||
            view.phase == GainPhase.reading ||
            view.phase == GainPhase.applying)) {
      return;
    }
    final reason = _gainBlocked(input, view.plan, moving: view.inFlight);
    if (reason != null) _stopGain(reason);
  }

  @override
  void _pollGain() {
    if (_gainDisposed) return;
    final now = _gainClock.elapsedMilliseconds;
    _abandonedGain.removeWhere((_, request) => now >= request.until);
    final request = _gainRequest;
    if (request != null && now >= request.until) _gainNoReply();
    if (_gain.value?.canApply == true && now >= _gainUntil) {
      _stopGain('Review expired');
    }
    _observeGain();
    final scope = _gainScope;
    if (scope != _gainInspected) {
      _gainOptions = const [];
      if (_gainRequest?.operation == 'capabilities') _gainRequest = null;
      if (_gainRequest != null) return;
      _gainInspected = scope;
      if (scope != null) _sendGain(scope, 'capabilities');
    }
  }

  void _gainNoReply() {
    final request = _gainRequest;
    if (request == null) return;
    _stopGain('No mixer reply');
    _gainRequest = null;
    final view = _gain.value;
    if (request.operation == 'apply' && view != null) {
      _gain.value = GainReview(
        view.key,
        GainPhase.uncertain,
        plan: view.plan,
        deltaDb: view.deltaDb,
        message: 'Verify mixer levels',
      );
    }
  }

  String _gainReason(Map result) {
    final message = switch (result['message']) {
      final String said => plainMessage(said),
      _ => null,
    };
    if (message != null &&
        message.trim().isNotEmpty &&
        message.length <= 56 &&
        !message.contains('/') &&
        !message.contains('\n')) {
      return message;
    }
    return 'Check the signal path';
  }

  @override
  bool _receiveGain(Map<String, dynamic> frame) {
    if (_gainDisposed) return false;
    final id = frame['request_id'];
    final request = _abandonedGain[id] ?? _gainRequest;
    if (request == null ||
        id != request.id ||
        frame['operation'] != request.operation ||
        frame['epoch'] is! int ||
        frame['epoch'] != request.scope.epoch ||
        frame['driver'] != request.scope.driver ||
        frame['key'] != request.key) {
      return false;
    }
    final result = frame['result'];
    if (_abandonedGain.remove(id) != null) {
      final token = result is Map && result['status'] == 'preview'
          ? result['preview_id']
          : null;
      if (token is String && token.isNotEmpty && token.length <= 128) {
        _cancelGain(request.scope, request.key!, token, request.selector);
      }
      return false;
    }
    if (result is! Map || _gainClock.elapsedMilliseconds >= request.until) {
      _gainNoReply();
      return false;
    }
    _gainRequest = null;
    if (request.operation == 'capabilities') {
      if (request.scope != _gainScope) return false;
      _gainOptions = GainEligibility.options(result);
      return _gainOptions.isNotEmpty;
    }
    final view = _gain.value, input = _gainOwner;
    if (view == null || input == null) return false;
    final reason = _gainReason(result);
    if (request.operation == 'apply') {
      _gainPermit = null;
      final sameWriter =
          _sameGainHost(request.scope) &&
          request.scope.session == engine.session;
      final receipt = sameWriter ? view.receipt(result, reason) : null;
      _gain.value =
          receipt ??
          GainReview(
            view.key,
            GainPhase.uncertain,
            plan: view.plan,
            deltaDb: view.deltaDb,
            message: 'Verify mixer levels',
          );
      return false;
    }
    final token = result['preview_id'], ttl = result['valid_for_ms'];
    if (result['status'] != 'preview' ||
        token is! String ||
        token.isEmpty ||
        token.length > 128 ||
        ttl is! int ||
        ttl <= 0) {
      _gain.value = GainReview(view.key, GainPhase.refused, message: reason);
      return false;
    }
    _gainPermit = token;
    _gainUntil = request.started + ttl;
    final plan = GainPlan.parse(
      result['preview'],
      _gainDestination,
      allMonitors: _gainAll,
      inputLabel: input.label,
    );
    final blocked = _gainBlocked(input, plan);
    if (plan == null ||
        !_gainOpen ||
        blocked != null ||
        request.scope != _gainScope ||
        _gainClock.elapsedMilliseconds >= _gainUntil) {
      _stopGain(blocked ?? 'Review expired');
      return false;
    }
    _gain.value = GainReview(view.key, GainPhase.preview, plan: plan);
    return false;
  }

  void _disposeGain() {
    _interruptGain();
    _gainDisposed = true;
    _gainRequest = null;
    _abandonedGain.clear();
    _gain.dispose();
  }
}
