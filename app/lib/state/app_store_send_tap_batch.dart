part of 'app_store.dart';

abstract interface class _AppStoreSendTapsContract implements SendTapStore {
  void _receiveSendTaps(Map<String, dynamic> frame);
  void _pollSendTaps(double now);
  void _interruptSendTaps();
  void _suspendSendTaps();
  bool _sendTapCommandAllowed(Map command);
}

mixin _AppStoreSendTaps on _AppStoreContext, _AppStoreMixCopy, _AppStoreStrips {
  _MixRequest? _tapRequest;
  SendTapMenu? _tapMenu;
  SendTapReview? _tapReview, _applyingTaps;
  Completer<void>? _tapExpiry;
  String? _tapPermit;
  double? _tapDeadline;
  int _tapSequence = 0;

  Object get _tapOwner =>
      (_mixScope, engine.linkIp, engine.model, _mixLayerRevision, engine.parameterMetadata);

  bool? _tapMute(List<String> outputs) {
    bool? result;
    for (final key in outputs) {
      final ch = engine.strips.where((s) => s.key == key).singleOrNull?.ch;
      if (ch == null ||
          !_mixMemberAvailable(key) ||
          !engine.valueKnown(ch, 'mute') ||
          _presetVerifiedFields[ch]?.contains('mute') != true ||
          ps.isPending(_maps, ch, 'mute') ||
          _presetEditingBlocked(ch, 'mute')) {
        return null;
      }
      final mute = _confirmedMute[ch];
      if (mute == null ||
          result != null && result != mute ||
          !mute && (engine.clientPolicy?.allowMain == false || !_accessParamAllowed(ch, 'mute'))) {
        return null;
      }
      result = mute;
    }
    return result;
  }

  // Reuse the single-send guard, including the stored level and inactive
  // assignment. The tap field and all coupled legs must agree with the desk.
  SendTapInput? _tapInput(String lead, Map<String, String> fields) {
    final strip = engine.strips.where((s) => s.key == lead).singleOrNull;
    if (strip == null) return null;
    final field = fields.values.first;
    final scope = _inputScope(strip.ch, field);
    if (scope == null ||
        !scope.native ||
        scope.members.isEmpty ||
        scope.members.first != strip.ch ||
        scope.witnesses.isEmpty ||
        !listEquals(scope.fields, fields.values.toList())) {
      return null;
    }
    final snapshot = _sendSnapshot(scope);
    final value = _maps.confirmed[strip.ch]?[field];
    if (snapshot == null || value is! num || !value.isFinite || value != value.toInt()) {
      return null;
    }
    final current = parameterChoices(
      parameterPresentation(
        engine.parameterMetadata[field],
        (leaf) => _sendParamValue(strip.ch, leaf),
      ),
    ).where((o) => o.value == value).singleOrNull?.label;
    if (current == null || current.trim().isEmpty) return null;
    final members = <String>[], names = <String>{};
    for (final ch in scope.members) {
      final source = engine.strips.where((s) => s.ch == ch).singleOrNull;
      if (source == null ||
          !_mixMemberAvailable(source.key) ||
          !isMixerStripVisible(source) ||
          !_accessParamAllowed(ch, field)) {
        return null;
      }
      final policy = engine.clientPolicy;
      if (policy != null && policy.maxFader < 1) {
        final level = _maps.confirmed[ch]?[_mixRoute!.level];
        final law = lawForDriver(engine.driver);
        if (level is! num ||
            !level.isFinite ||
            law == null ||
            !policy.allowsFader(law.fromDb(level.toDouble()))) {
          return null;
        }
      }
      members.add(source.key);
      final name = source.name.trim();
      if (name.isNotEmpty && name != _mixStripLabel(source.key)) {
        names.add(name);
      }
    }
    final numbers = members.map(_mixStripLabel).join(' + ');
    return (
      members: List.unmodifiable(members),
      label: [numbers, ...names].join('  '),
      tap: value.toInt(),
      current: current,
      proof: (scope.generation, scope.revision, snapshot),
    );
  }

  @override
  Future<SendTapMenu?> inspectSendTaps({SendTapMenu? refreshing}) async {
    final scope = _mixScope;
    final owner = _tapOwner;
    final visibility = _monitorVisibility;
    if (!_monitorForeground ||
        scope == null ||
        _tapRequest != null ||
        refreshing != null && !sendTapsCurrent(refreshing) ||
        _mixRoute?.target != scope.source ||
        !sendsOnFaders ||
        engine.clientPolicy?.waiting == true) {
      return null;
    }
    final outputs = _mixMembers(scope.source);
    if (outputs.isEmpty ||
        !outputs.contains(scope.source) ||
        outputs.toSet().length != outputs.length ||
        _tapMute(outputs) == null) {
      return null;
    }
    if (refreshing == null) {
      _interruptSendTaps();
    } else {
      clearSendTapReview(refreshing);
    }
    final result = await _requestTaps(scope, 'inspect');
    final caps = result['capabilities'];
    if (visibility != _monitorVisibility ||
        owner != _tapOwner ||
        refreshing != null && !sendTapsCurrent(refreshing) ||
        result['status'] != 'available' ||
        caps is! Map ||
        caps['destination_mute'] != true ||
        caps['destinations'] is! List) {
      return null;
    }
    final keys = caps['strips'];
    if (keys is! List ||
        keys.isEmpty ||
        keys.length > 256 ||
        keys.toSet().length != keys.length ||
        !keys.every((k) => k is String && k.isNotEmpty && !outputs.contains(k))) {
      return null;
    }
    final fields = <String, String>{};
    Map<int, String>? choices;
    for (final output in outputs) {
      final route = _routes[output];
      final descriptor = (caps['destinations'] as List)
          .whereType<Map>()
          .where((d) => d['key'] == output)
          .singleOrNull;
      final field = descriptor?['field'], options = descriptor?['choices'];
      if (route == null ||
          route.target != output ||
          field is! String ||
          field != 'send${route.slot}_tap' ||
          !engine.supportedParams.contains(field) ||
          fields.containsValue(field) ||
          options is! List ||
          options.isEmpty) {
        return null;
      }
      final advertised = parameterChoices(
        parameterPresentation(engine.parameterMetadata[field], (_) => null),
      );
      final table = <int, String>{};
      for (final option in options) {
        if (option is! Map) return null;
        final n = option['value'], text = option['label'];
        if (n is! int ||
            text is! String ||
            text.trim().isEmpty ||
            table.containsKey(n) ||
            advertised.where((o) => o.value == n).singleOrNull?.label != text) {
          return null;
        }
        table[n] = text;
      }
      if (choices != null && !mapEquals(table, choices)) return null;
      choices = table;
      fields[output] = field;
    }
    final inputs = [
      for (final key in keys.cast<String>())
        if (_tapInput(key, fields) case final input?)
          if (input.members.every(keys.contains)) input,
    ];
    final seen = <String>{};
    if (choices == null ||
        !inputs.any((i) => choices!.containsKey(i.tap)) ||
        !inputs.every((i) => i.members.every(seen.add))) {
      return null;
    }
    final next = SendTapMenu(
      owner: owner,
      destination: scope.source,
      title: outputs.map(_mixLabel).join(' + '),
      outputs: List.unmodifiable(outputs),
      strips: List.unmodifiable(keys.cast<String>()),
      fields: Map.unmodifiable(fields),
      choices: Map.unmodifiable(choices),
      inputs: List.unmodifiable(inputs),
    );
    if (refreshing != null && !refreshing.sameLayout(next)) return null;
    return _tapMenu = next;
  }

  @override
  bool sendTapsCurrent(SendTapMenu menu) =>
      identical(menu, _tapMenu) &&
      menu.owner == _tapOwner &&
      _mixRoute?.target == menu.destination &&
      listEquals(menu.outputs, _mixMembers(menu.destination)) &&
      _tapMute(menu.outputs) != null;

  bool _inputsCurrent(SendTapMenu menu, List<SendTapInput> inputs, {SendTapReview? applied}) {
    if (!sendTapsCurrent(menu)) return false;
    for (final input in inputs) {
      final current = _tapInput(input.members.first, menu.fields);
      if (current == null ||
          !listEquals(current.members, input.members) ||
          (applied == null
              ? current.proof != input.proof
              : current.tap != input.tap && current.tap != applied.tap)) {
        return false;
      }
    }
    return true;
  }

  @override
  Future<SendTapReview> previewSendTaps(SendTapMenu menu, Set<String> selected, int tap) async {
    clearSendTapReview(menu);
    final visibility = _monitorVisibility;
    if (!_monitorForeground) throw const SendTapException.reread('Review expired.');
    final inputs = menu.editable.where((input) => selected.contains(input.members.first)).toList();
    if (inputs.isEmpty ||
        inputs.length != selected.length ||
        !menu.choices.containsKey(tap) ||
        !_inputsCurrent(menu, inputs)) {
      throw const SendTapException.reread('Sends changed.');
    }
    final deadline = _monitorReviewDeadline;
    final result = await _requestTaps(
      _mixScope!,
      'preview',
      strips: [for (final input in inputs) ...input.members],
      tap: tap,
    );
    if (visibility != _monitorVisibility) {
      throw const SendTapException.reread('Review expired.');
    }
    if (result['status'] != 'preview') {
      if (result['message'] == 'Mute the destination first') {
        throw const SendTapException('Mute the mix first.');
      }
      if (SendTapReview.refusedBeforeWrite(result)) {
        throw const SendTapException.reread('Review changed.');
      }
      throw const SendTapException('Review unavailable. Check links and access.');
    }
    if (!_inputsCurrent(menu, inputs)) {
      throw const SendTapException.reread('Sends changed.');
    }
    final expired = Completer<void>();
    final review = SendTapReview.parse(menu, inputs, tap, result, expired.future);
    if (review.muted != _tapMute(menu.outputs)) {
      throw const SendTapException.reread('Destination mute changed.');
    }
    if (review.changes > 0) {
      final id = result['preview_id'];
      if (id is! String || id.isEmpty || _nowMs() >= deadline) {
        throw const SendTapException.reread('Review expired.');
      }
      _tapPermit = id;
      _tapDeadline = deadline;
      _tapReview = review;
      _tapExpiry = expired;
    }
    return review;
  }

  bool _canApplyTaps(SendTapReview review) =>
      _inputsCurrent(review.menu, review.inputs) && review.muted == _tapMute(review.menu.outputs);

  @override
  Future<void> applySendTaps(SendTapReview review) async {
    final permit = _tapPermit, deadline = _tapDeadline;
    if (!_monitorForeground ||
        !identical(review, _tapReview) ||
        permit == null ||
        deadline == null ||
        _nowMs() >= deadline ||
        !_canApplyTaps(review)) {
      if (identical(review, _tapReview)) clearSendTapReview(review.menu);
      throw const SendTapException.reread('Review changed.');
    }
    clearSendTapReview(review.menu);
    final result = await _requestTaps(
      _mixScope!,
      'apply',
      strips: review.strips,
      tap: review.tap,
      token: permit,
      applying: review,
    );
    if (SendTapReview.refusedBeforeWrite(result)) {
      throw const SendTapException.reread('Review changed.');
    }
    if (result['status'] != 'verified' ||
        !review.verified(result['progress']) ||
        !_inputsCurrent(review.menu, review.inputs, applied: review)) {
      throw const SendTapException('Unconfirmed · Check mute and tap points.');
    }
  }

  Future<Map<String, dynamic>> _requestTaps(
    _MixScope scope,
    String operation, {
    List<String>? strips,
    int? tap,
    String? token,
    SendTapReview? applying,
  }) {
    if (!_monitorForeground || _tapRequest != null || scope != _mixScope) {
      throw const SendTapException('Mixer busy or disconnected.');
    }
    final id = 'taps-${DateTime.now().microsecondsSinceEpoch}-${++_tapSequence}';
    final payload = jsonEncode({
      'cmd': 'send_tap_batch',
      'request_id': id,
      'driver': scope.driver,
      'epoch': scope.epoch,
      'operation': operation,
      if (strips != null) 'destination': scope.source,
      'strips': ?strips,
      'tap': ?tap,
      'preview_id': ?token,
      if (applying?.needsMute == true) 'mute_destination': true,
    });
    _applyingTaps = applying;
    final request = _tapRequest = _MixRequest(
      scope,
      id,
      operation,
      payload,
      _nowMs() + (applying == null ? 20000 : 45000),
    );
    unawaited(
      _command(scope.client, payload).catchError((Object _) {
        if (identical(_tapRequest, request)) _interruptSendTaps();
      }),
    );
    return request.done.future;
  }

  @override
  bool _sendTapCommandAllowed(Map command) {
    final req = _tapRequest;
    if (!_monitorForeground ||
        req == null ||
        req.scope != _mixScope ||
        jsonEncode(command) != req.payload) {
      return false;
    }
    final applying = _applyingTaps;
    return req.operation != 'apply' || applying != null && _canApplyTaps(applying);
  }

  @override
  void _receiveSendTaps(Map<String, dynamic> frame) {
    final req = _tapRequest;
    if (req == null ||
        frame['request_id'] != req.id ||
        frame['driver'] != req.scope.driver ||
        frame['epoch'] is! int ||
        frame['epoch'] != req.scope.epoch ||
        frame['operation'] != req.operation) {
      return;
    }
    final result = frame['result'];
    if (_nowMs() >= req.deadline || req.scope != _mixScope || result is! Map<String, dynamic>) {
      _interruptSendTaps();
      return;
    }
    _tapRequest = null;
    _applyingTaps = null;
    req.done.complete(result);
  }

  @override
  void _pollSendTaps(double now) {
    final req = _tapRequest;
    if (req != null && (req.scope != _mixScope || now >= req.deadline) ||
        _tapMenu != null && _tapMenu!.owner != _tapOwner) {
      _interruptSendTaps();
    } else if (_tapDeadline != null && now >= _tapDeadline!) {
      _tapExpiry?.complete();
      clearSendTapReview(_tapMenu!);
    }
  }

  @override
  void stopSendTaps(SendTapReview review) {
    final req = _tapRequest;
    if (req == null || req.operation != 'apply' || !identical(_applyingTaps, review)) {
      return;
    }
    _applyingTaps = null;
    unawaited(
      _api
          .cmd(req.scope.client, jsonEncode({'cmd': 'native_library_cancel', 'request_id': req.id}))
          .catchError((Object _) {}),
    );
  }

  @override
  void clearSendTapReview(SendTapMenu menu) {
    if (!identical(_tapMenu, menu)) return;
    _tapReview = null;
    _tapExpiry = null;
    _tapDeadline = null;
    _tapPermit = null;
  }

  @override
  void closeSendTaps(SendTapMenu menu) {
    if (identical(_tapMenu, menu)) _interruptSendTaps();
  }

  @override
  void _suspendSendTaps() {
    if (_applyingTaps case final active?) stopSendTaps(active);
    final expiry = _tapExpiry;
    if (_tapMenu case final menu?) clearSendTapReview(menu);
    expiry?.complete();
  }

  @override
  void _interruptSendTaps() {
    if (_applyingTaps case final active?) stopSendTaps(active);
    if (_tapMenu case final menu?) clearSendTapReview(menu);
    _tapMenu = null;
    final req = _tapRequest;
    _tapRequest = null;
    req?.done.complete({'status': 'uncertain'});
  }
}
