part of 'app_store.dart';

abstract interface class _AppStoreLayerActionsContract {
  void _receiveLayerAction(Map<String, dynamic> frame);
  void _pollLayerAction(double now);
  void _observeLayerValues(Map<String, dynamic> frame);
  void _interruptLayerAction();
  bool _layerActionCommandAllowed(Map command);
}

/// Only one review per client. [owner] is the original control handle, never
/// a saved layer id. Its visibility, binding and access must remain current.
class _LayerRun {
  final Object owner;
  final _MixScope scope;
  final List<LayerTarget> actions;
  final bool Function() current;
  final ValueChanged<LayerReview> publish;
  final double deadline;
  LayerReview review = const LayerReview(LayerStage.checking);
  String? token;
  bool inFlight = false;

  _LayerRun(this.owner, this.scope, this.actions, this.current, this.publish, this.deadline);

  bool matchesSource(Map<String, dynamic> result, LayerReview parsed) {
    final handle = owner;
    return handle is _SceneRecallHandle ? handle.matches(result, parsed) : result['scene'] == null;
  }
}

mixin _AppStoreLayerActions on _AppStoreContext, _AppStoreMixCopy, _AppStoreStrips {
  _LayerRun? _run;
  _MixRequest? _layerRequest;
  int _layerSequence = 0;
  int _remapRevision = 0;

  bool _layerInputAvailable(
    Strip strip, [
    LayerField field = LayerField.mute,
    String? partner,
    bool shared = false,
    bool readOnly = false,
  ]) {
    if (_transportError.isNotEmpty ||
        !_mixMemberAvailable(strip.key) ||
        !(readOnly
            ? _controlReadable(strip.ch, field.name)
            : canEditControl(strip.ch, field.name)) ||
        const [
          'mute',
          'fader',
          'pan',
          'source',
          'name',
        ].any((id) => ps.isPending(_maps, strip.ch, id))) {
      return false;
    }
    final pair = engine.stereoPairs.where((p) => p.contains(strip.ch)).firstOrNull;
    if (partner != null) {
      final peer = engine.strips.where((s) => s.key == partner).singleOrNull;
      if (peer == null ||
          peer.ch == strip.ch ||
          pair == null ||
          pair.length != 2 ||
          !pair.contains(peer.ch) ||
          pair.any(
            (ch) =>
                ps.isPending(_maps, ch, 'link') ||
                !engine.valueCurrent(ch, 'link') ||
                engine.params[ch]?['link'] != true,
          )) {
        return false;
      }
      final scope = _inputScope(strip.ch, field.name);
      return scope != null &&
          (!scope.native ||
              (shared
                  ? scope.members.length == 2 && scope.members.toSet().containsAll(pair)
                  : scope.members.singleOrNull == strip.ch));
    }
    return pair == null ||
        !pair.any((ch) => ps.isPending(_maps, ch, 'link') || engine.params[ch]?['link'] == true);
  }

  // A cached identity can veto a stale selection. Review still requires
  // the engine's independent reads when either field is unknown locally.
  bool _layerIdentityMatches(Strip strip, String name, String source) =>
      (!engine.valueKnown(strip.ch, 'name') || strip.name == name) &&
      (!engine.valueKnown(strip.ch, 'source') || engine.params[strip.ch]?['source'] == source);

  // Observations may invalidate a preview. Only the driver's fresh read
  // and the matching step receipt can confirm a write.
  bool _matchesLayerRow(Strip strip, LayerActionRow row) {
    bool matches(LayerField field, Object expected) {
      if (!engine.valueKnown(strip.ch, field.name)) return true;
      final value = switch (field) {
        LayerField.mute => strip.muted,
        LayerField.fader => strip.fader,
        LayerField.pan => engine.params[strip.ch]?['pan'],
      };
      if (value == expected) return true;
      // The descriptor and normalized echo can differ by one float32
      // rounding. Neither the displayed dB nor its fader law is a guard.
      return value is num && expected is num && value.isFinite &&
          (value - expected).abs() <= math.max(value.abs(), expected.abs()) * 1.2e-7;
    }

    final companion = row.companion;
    return _layerIdentityMatches(strip, row.name, row.source) &&
        matches(row.action.field, row.before.value) &&
        (companion == null ||
            matches(row.action.field == LayerField.mute ? LayerField.fader : LayerField.mute,
                companion.value));
  }

  @override
  void _observeLayerValues(Map<String, dynamic> frame) {
    final run = _run;
    if (run == null || run.review.stage != LayerStage.ready) return;
    final type = frame['type'];
    if (type != 'param' && type != 'params' && type != 'param_invalidated' &&
        type != 'state') {
      return;
    }
    _checkLayerRows(run, channel: frame['ch'],
        invalidated: type == 'param_invalidated' ? frame['fields'] : null);
  }

  bool _checkLayerRows(_LayerRun run, {Object? channel, Object? invalidated}) {
    final handle = run.owner;
    if (handle is _SceneRecallHandle && handle.origins.isNotEmpty && invalidated is List) {
      // A donor can be absent from the destination rows. Loss of its
      // identity or link information invalidates the review as well.
      for (final origin in handle.origins.values) {
        final donor = engine.strips.where((s) => s.key == origin.strip).singleOrNull;
        if (donor == null ||
            (channel == null || donor.ch == channel) &&
                invalidated.any((k) => k == 'link' || k == 'source' || k == 'name')) {
          _stopLayerRun('Input changed. Review again.');
          return false;
        }
      }
    }
    for (final row in run.review.rows) {
      final strip = engine.strips.where((s) => s.key == row.action.strip).singleOrNull;
      if (strip != null && channel != null && strip.ch != channel) continue;
      final lostControl = invalidated is List && invalidated.any((k) =>
          k == row.action.field.name || k == 'source' || k == 'name' || k == 'link' ||
          row.companion != null && (k == 'mute' || k == 'fader'));
      if (strip == null || lostControl || !_matchesLayerRow(strip, row)) {
        _stopLayerRun('Input changed. Review again.');
        return false;
      }
    }
    return true;
  }

  bool _layerInputsCurrent(_LayerRun run) {
    for (final action in run.actions) {
      final strip = engine.strips.where((s) => s.key == action.strip).firstOrNull;
      if (strip == null) return false;
      final handle = run.owner;
      if (handle is _SceneRecallHandle) {
        final input = handle.inputs[action.strip];
        if (input == null ||
            !_layerInputAvailable(strip, action.field, input.partner, input.shared) ||
            !_layerIdentityMatches(strip, input.name, input.source)) {
          return false;
        }
      } else if (!_layerInputAvailable(strip, action.field) ||
          action.field == LayerField.fader &&
              engine.clientPolicy?.allowsFader(action.target.value) == false) {
        return false;
      }
    }
    return true;
  }

  Future<LayerActionMenu> inspectLayerActions(Set<String> allowed) async {
    final scope = _mixScope;
    if (scope == null || _run != null || _layerRequest != null || _transportError.isNotEmpty) {
      return const LayerActionMenu.disabled('Mixer unavailable.');
    }
    if (allowed.isEmpty) {
      return const LayerActionMenu.disabled('No channels can be changed here.');
    }
    final result = await _requestLayerAction(scope, 'inspect');
    final keys = result['strips'], limit = result['max_steps'], presets = result['levels'];
    if (scope != _mixScope ||
        result['status'] != 'available' ||
        keys is! List ||
        keys.length > engine.strips.length ||
        !keys.every((key) => key is String && key.isNotEmpty) ||
        keys.toSet().length != keys.length ||
        presets is! Map<String, dynamic> ||
        presets.keys.any((key) => !keys.contains(key)) ||
        limit is! int ||
        limit < 0 ||
        limit > keys.length) {
      return const LayerActionMenu.disabled();
    }
    final eligible = keys.cast<String>().toSet().intersection(allowed);
    final mutes = {
      for (final strip in engine.strips)
        if (eligible.contains(strip.key) && _layerInputAvailable(strip)) strip.key,
    };
    final levels = <String, List<LayerValue>>{};
    for (final strip in engine.strips) {
      final key = strip.key;
      if (!eligible.contains(key) ||
          !presets.containsKey(key) ||
          !_layerInputAvailable(strip, LayerField.fader)) {
        continue;
      }
      final rows = presets[key];
      if (rows is! List || rows.isEmpty || rows.length > 128) {
        return const LayerActionMenu.disabled();
      }
      final choices = <LayerValue>[];
      final values = <Object>{};
      final labels = <String>{};
      for (final row in rows) {
        final level = LayerField.fader.parse(row);
        if (level == null ||
            !values.add(level.value) ||
            !labels.add(level.label) ||
            engine.clientPolicy?.allowsFader(level.value) == false) {
          return const LayerActionMenu.disabled();
        }
        choices.add(level);
      }
      levels[key] = List.unmodifiable(choices);
    }
    // In the order of the mixer.
    final strips = {
      for (final strip in engine.strips)
        if (mutes.contains(strip.key) || levels.containsKey(strip.key)) strip.key,
    };
    if (strips.isEmpty || limit == 0) {
      return const LayerActionMenu.disabled('No channels can be changed here.');
    }
    return LayerActionMenu(
      Set.unmodifiable(strips),
      Set.unmodifiable(mutes),
      Map.unmodifiable(levels),
      math.min(limit, strips.length),
    );
  }

  Future<void> reviewLayerActions(
    Object owner,
    List<LayerTarget> actions,
    bool Function() current,
    ValueChanged<LayerReview> publish,
  ) => _reviewControls(owner, orderedSteps(actions), current, publish);

  Future<void> _reviewControls(
    Object owner,
    List<LayerTarget> actions,
    bool Function() current,
    ValueChanged<LayerReview> publish,
  ) async {
    final scope = _mixScope;
    if (scope == null ||
        _run != null ||
        _layerRequest != null ||
        actions.isEmpty ||
        actions.map((a) => a.strip).toSet().length != actions.length ||
        (owner is _SceneRecallHandle
            ? actions.any((a) => a.field != actions.first.field)
            : actions.any((a) => a.field == LayerField.pan)) ||
        !current()) {
      publish(const LayerReview(LayerStage.stopped, message: 'Mixer busy or unavailable.'));
      return;
    }
    final run = _run = _LayerRun(
      owner,
      scope,
      List.unmodifiable(actions),
      current,
      publish,
      _nowMs() + 60000,
    );
    if (!_stillCurrent(run)) return;
    final result = await _requestLayerAction(
      scope,
      'prepare',
      run,
      owner is _SceneRecallHandle ? owner.scene : null,
    );
    // If the screen lost authority while preparation was in flight,
    // revoke the matching token without publishing a stale review.
    final token = result['token'];
    if (result['status'] == 'prepared' &&
        token is String &&
        token.isNotEmpty &&
        token.length <= 128) {
      run.token = token;
    }
    if (!_stillCurrent(run)) return;
    final review = LayerReview.read(result, run.actions, run.review);
    if (review == null || review.stage != LayerStage.ready || !run.matchesSource(result, review)) {
      _stopLayerRun(LayerReview.failure(result));
      return;
    }
    run.review = review;
    if (_stillCurrent(run)) run.publish(review);
  }

  Future<void> runLayerActions(Object owner, LayerReview reviewed) async {
    final run = _run;
    if (run == null ||
        !identical(owner, run.owner) ||
        !identical(run.review, reviewed) ||
        reviewed.stage != LayerStage.ready ||
        _layerRequest != null ||
        !_stillCurrent(run)) {
      return;
    }
    // Looking at a scene changes nothing. This does.
    if (run.owner is _SceneRecallHandle) _clearUndo();
    run.publish(run.review = LayerReview(LayerStage.running, rows: reviewed.rows));
    while (_stillCurrent(run)) {
      run.inFlight = true;
      final result = await _requestLayerAction(run.scope, 'step', run);
      if (!_stillCurrent(run)) return;
      final review = LayerReview.read(result, run.actions, run.review);
      if (review == null ||
          !run.matchesSource(result, review) ||
          (review.stage == LayerStage.running && result['token'] == run.token)) {
        _stopLayerRun(LayerReview.failure(result));
        return;
      }
      run.inFlight = false;
      run.token = result['token'] as String?;
      run.review = review;
      if (review.stage != LayerStage.running) {
        _run = null;
        run.publish(review);
        return;
      }
      if (!_stillCurrent(run)) return;
      run.publish(review);
    }
  }

  void cancelLayerActions(Object owner) {
    if (identical(_run?.owner, owner)) _stopLayerRun('Stopped.');
  }

  bool _stillCurrent(_LayerRun run) {
    if (!identical(_run, run)) return false;
    if (run.deadline <= _nowMs()) {
      _stopLayerRun('This took too long. Check the mixer.');
      return false;
    }
    if (run.scope != _mixScope || !run.current() || !_layerInputsCurrent(run)) {
      _interruptLayerAction();
      return false;
    }
    return run.review.stage != LayerStage.ready || _checkLayerRows(run);
  }

  String _layerRequestId() => 'layer-${DateTime.now().microsecondsSinceEpoch}-${++_layerSequence}';

  Future<Map<String, dynamic>> _requestLayerAction(
    _MixScope scope,
    String operation, [
    _LayerRun? run,
    Map<String, Object>? scene,
  ]) {
    final id = _layerRequestId();
    final owner = run?.owner;
    final payload = jsonEncode({
      'cmd': 'layer_action',
      'request_id': id,
      'driver': scope.driver,
      'epoch': scope.epoch,
      'operation': operation,
      'scene': ?scene,
      if (operation == 'prepare')
        if (owner is _SceneRecallHandle && owner.origins.isNotEmpty) ...{
          'field': run!.actions.first.field.name,
          'remap': [for (final action in run.actions) owner.remapStep(action.strip)],
        } else if (run!.actions.first.field == LayerField.mute || scene == null)
          'actions': [for (final action in run.actions) action.toStep()]
        else ...{
          'field': run.actions.first.field.name,
          'strips': [for (final action in run.actions) action.strip],
        },
      if (operation == 'step') ...{'token': run!.token, 'index': run.review.completed},
    });
    final request = _layerRequest = _MixRequest(scope, id, operation, payload, _nowMs() + 10000);
    unawaited(
      _command(scope.client, payload).catchError((Object _) {
        if (identical(_layerRequest, request)) _interruptLayerAction();
      }),
    );
    return request.done.future;
  }

  @override
  bool _layerActionCommandAllowed(Map command) {
    final request = _layerRequest;
    final run = _run;
    return request != null &&
        request.scope == _mixScope &&
        request.deadline > _nowMs() &&
        request.payload == jsonEncode(command) &&
        (request.operation == 'inspect' || request.operation == 'inspect_remap'
            ? run == null && (request.operation == 'inspect' || _monitorForeground)
            : run != null &&
                  run.current() &&
                  _layerInputsCurrent(run) &&
                  run.scope == request.scope &&
                  run.deadline > _nowMs() &&
                  (request.operation == 'prepare'
                      ? run.review.stage == LayerStage.checking
                      : request.operation == 'step' &&
                            run.review.stage == LayerStage.running &&
                            run.token != null));
  }

  @override
  void _receiveLayerAction(Map<String, dynamic> frame) {
    final request = _layerRequest;
    if (request == null ||
        frame['request_id'] != request.id ||
        frame['driver'] != request.scope.driver ||
        frame['epoch'] != request.scope.epoch ||
        frame['operation'] != request.operation) {
      return;
    }
    final result = frame['result'];
    if (frame['epoch'] is! int ||
        request.scope != _mixScope ||
        request.deadline <= _nowMs() ||
        result is! Map<String, dynamic>) {
      _interruptLayerAction();
      return;
    }
    _layerRequest = null;
    request.done.complete(result);
  }

  @override
  void _pollLayerAction(double now) {
    final request = _layerRequest;
    if (request != null && (request.deadline <= now || request.scope != _mixScope)) {
      _stopLayerRun('Connection lost or timed out. Check the mixer.');
      return;
    }
    final run = _run;
    if (run != null) _stillCurrent(run);
  }

  @override
  void _interruptLayerAction() => _stopLayerRun('Mixer or access changed. Review again.');

  void _stopLayerRun(String reason) {
    final run = _run;
    final request = _layerRequest;
    _run = null;
    _layerRequest = null;
    request?.done.complete({'status': 'cancelled'});
    if (run == null) return;
    // A revocation never writes audio. It remains valid after local access
    // is withdrawn, but only for this original actor and one-use token.
    if (run.token != null) {
      unawaited(
        _api
            .cmd(
              run.scope.client,
              jsonEncode({
                'cmd': 'layer_action',
                'request_id': _layerRequestId(),
                'driver': run.scope.driver,
                'epoch': run.scope.epoch,
                'operation': 'cancel',
                'token': run.token,
              }),
            )
            .catchError((Object _) {}),
      );
    }
    run.publish(run.review.stopped(reason, inFlight: run.inFlight));
  }
}

/// A scene selection can only prepare saved states, never arbitrary toggles.
class _SceneRecallHandle implements LayerActionHandle {
  final AppStore store;
  final Map<String, Object> scene;
  final Map<String, SavedInput> inputs;
  final bool Function() current;
  final Map<String, SceneRemapTarget> origins;
  _SceneRecallHandle(this.store, this.scene, this.inputs, this.current, {this.origins = const {}});

  Map<String, String> remapStep(String to) => {
    'from': origins[to]!.strip,
    'to': to,
    'name': inputs[to]!.name,
    'source': inputs[to]!.source,
  };

  bool matches(Map<String, dynamic> result, LayerReview parsed) {
    final target = result['scene'];
    if (target is! Map<String, dynamic> ||
        !mapEquals(target, scene) ||
        parsed.rows.length != inputs.length) {
      return false;
    }
    for (final row in parsed.rows) {
      final expected = inputs[row.action.strip];
      if (expected == null ||
          row.origin != origins[row.action.strip] ||
          row.action != expected.action ||
          row.source != expected.source ||
          row.name != expected.name ||
          row.partner != expected.partner ||
          row.shared != expected.shared) {
        return false;
      }
    }
    return true;
  }

  @override
  Future<void> reviewActions(bool Function() visible, ValueChanged<LayerReview> update) =>
      store._reviewControls(
        this,
        [
          // Match the server order. Mutes first, followed by unmutes.
          for (final input in inputs.values)
            if (input.action.target.value != false) input.action,
          for (final input in inputs.values)
            if (input.action.target.value == false) input.action,
        ],
        () => visible() && current(),
        update,
      );

  @override
  Future<void> runActions(LayerReview reviewed) => store.runLayerActions(this, reviewed);

  @override
  void cancelActions() => store.cancelLayerActions(this);
}

extension SceneInputRecall on AppStore {
  Future<SceneRecallMenu> inspectSceneControls({
    required String name,
    required bool Function() visible,
    int? number,
    String? show,
  }) async {
    final scope = _mixScope;
    final revision = engine.localLibrary?.revision;
    final generation = libraryGeneration;
    final visibility = _monitorVisibility;
    bool current() =>
        _monitorForeground &&
        visibility == _monitorVisibility &&
        visible() &&
        scope == _mixScope &&
        libraryWritable &&
        generation == libraryGeneration &&
        engine.localLibrary?.revision == revision;
    if (scope == null ||
        revision == null ||
        !current() ||
        _run != null ||
        _layerRequest != null ||
        (number == null) == (show == null)) {
      return const SceneRecallMenu.disabled('Scene or mixer unavailable.');
    }
    final scene = <String, Object>{
      'name': name,
      'revision': revision,
      'number': ?number,
      'show': ?show,
    };
    final result = await _requestLayerAction(scope, 'inspect', null, scene);
    if (!current()) return const SceneRecallMenu.disabled('Mixer or scene changed.');
    if (result['status'] == 'unsupported') {
      return const SceneRecallMenu.disabled('Selective recall is not possible on this mixer.');
    }
    if (result['status'] != 'available') {
      return SceneRecallMenu.disabled(LayerReview.failure(result));
    }
    final saved = result['saved'], limit = result['max_steps'], target = result['scene'];
    if (saved is! Map<String, dynamic> ||
        saved.length > engine.strips.length ||
        target is! Map<String, dynamic> ||
        !mapEquals(target, scene) ||
        limit is! int ||
        limit < 0 ||
        limit > saved.length) {
      return const SceneRecallMenu.disabled();
    }
    final inputs = <LayerField, List<SavedInput>>{};
    for (final strip in engine.strips) {
      final data = saved[strip.key];
      if (data is! Map) continue;
      final label = data['name'], source = data['source'];
      if (label is! String ||
          label.length > 128 ||
          source is! String ||
          source.trim().isEmpty ||
          source.length > 256 ||
          RegExp(r'[\x00-\x1f\x7f]').hasMatch(label + source)) {
        return const SceneRecallMenu.disabled();
      }
      final partner = data['partner'];
      final shared = data['shared'] ?? const [];
      if (shared is! List ||
          shared.toSet().length != shared.length ||
          shared.any((id) => !LayerField.values.any((f) => f.name == id)) ||
          partner == null && shared.isNotEmpty ||
          partner != null &&
              (partner is! String || partner == strip.key || !saved.containsKey(partner))) {
        return const SceneRecallMenu.disabled();
      }
      if (!_layerIdentityMatches(strip, label, source)) continue;
      for (final field in LayerField.values) {
        final key = field == LayerField.mute ? 'muted' : field.name;
        final coupled = shared.contains(field.name);
        if (!data.containsKey(key) ||
            !_layerInputAvailable(strip, field, partner as String?, coupled)) {
          continue;
        }
        final target = field.parse(data[key]);
        if (target == null) return const SceneRecallMenu.disabled();
        (inputs[field] ??= []).add((
          action: (strip: strip.key, field: field, target: target),
          name: label,
          source: source,
          partner: partner,
          shared: coupled,
        ));
      }
    }
    // A locally hidden, locked or stale partner excludes the whole pair.
    // Keep paired rows adjacent even if the provider changes display order.
    for (final entry in inputs.entries) {
      final byKey = {for (final row in entry.value) row.action.strip: row};
      final ordered = <String, SavedInput>{};
      for (final row in entry.value) {
        final key = row.action.strip;
        if (ordered.containsKey(key)) continue;
        if (row.partner == null) {
          ordered[key] = row;
          continue;
        }
        final peer = byKey[row.partner];
        if (peer == null || limit < 2) continue;
        if (peer.partner != key ||
            row.shared != peer.shared ||
            row.shared && row.action.target != peer.action.target) {
          return const SceneRecallMenu.disabled();
        }
        ordered[key] = row;
        ordered[peer.action.strip] = peer;
      }
      entry.value
        ..clear()
        ..addAll(ordered.values);
    }
    inputs.removeWhere((_, rows) => rows.isEmpty);
    final loadRemap = result['can_remap'] == true
        ? () => _inspectSceneRemap(scope, scene, current, inputs)
        : null;
    if (limit == 0 || inputs.isEmpty) {
      return SceneRecallMenu.disabled('No matching inputs.', loadRemap);
    }
    return SceneRecallMenu(
      Map.unmodifiable(
        inputs.map((key, values) => MapEntry(key, List<SavedInput>.unmodifiable(values))),
      ),
      limit,
      (field, keys) {
        final choices = inputs[field];
        if (!current() || choices == null || keys.isEmpty || keys.length > limit) return null;
        final selection = {
          for (final input in choices)
            if (keys.contains(input.action.strip)) input.action.strip: input,
        };
        if (selection.length != keys.length ||
            selection.values.any(
              (row) => row.partner != null && !selection.containsKey(row.partner),
            )) {
          return null;
        }
        return _SceneRecallHandle(this, scene, selection, current);
      },
      loadRemap: loadRemap,
    );
  }

  Future<SceneRemapMenu> _inspectSceneRemap(
    _MixScope scope,
    Map<String, Object> scene,
    bool Function() current,
    Map<LayerField, List<SavedInput>> sameLayout,
  ) async {
    const unavailable = SceneRemapMenu.disabled();
    if (!current() || _run != null || _layerRequest != null) return unavailable;
    final revision = ++_remapRevision;
    final result = await _requestLayerAction(scope, 'inspect_remap', null, scene);
    if (!current() || revision != _remapRevision) {
      return const SceneRemapMenu.disabled('Mixer or scene changed.');
    }
    if (result['status'] != 'available') {
      return SceneRemapMenu.disabled(LayerReview.failure(result));
    }
    final saved = result['saved'], destinations = result['destinations'];
    final excluded = result['excluded'], target = result['scene'], limit = result['max_steps'];
    final strips = {for (final strip in engine.strips) strip.key: strip};
    if (target is! Map<String, dynamic> ||
        !mapEquals(target, scene) ||
        saved is! Map<String, dynamic> ||
        destinations is! Map<String, dynamic> ||
        destinations.length != saved.length ||
        !saved.keys.every(destinations.containsKey) ||
        !saved.keys.every(strips.containsKey) ||
        excluded is! Map<String, dynamic> ||
        !excluded.keys.every(strips.containsKey) ||
        excluded.keys.any(saved.containsKey) ||
        limit is! int ||
        limit < 0 ||
        limit > saved.length) {
      return unavailable;
    }

    final blocked = <String, String>{};
    final live = <String, SceneRemapTarget>{};
    final choices = <LayerField, Map<String, SavedInput>>{};
    for (final entry in strips.entries) {
      final key = entry.key, strip = entry.value;
      if (!_mixMemberAvailable(key)) continue;
      if (excluded.containsKey(key)) {
        final reason = excluded[key];
        if (reason != 'linked' && reason != 'unavailable') return unavailable;
        blocked[key] = reason == 'linked' ? 'Linked' : 'Unavailable';
        continue;
      }
      if (!saved.containsKey(key)) continue;
      final data = saved[key], dest = destinations[key];
      if (data is! Map ||
          dest is! Map ||
          data.containsKey('partner') ||
          data.containsKey('shared') ||
          data['muted'] is! bool ||
          dest.length != 2) {
        return unavailable;
      }
      final origin = sceneRemapTarget(key, data['name'], data['source']);
      final input = sceneRemapTarget(key, dest['name'], dest['source']);
      if (origin == null || input == null) return unavailable;
      if (!_layerIdentityMatches(strip, input.name, input.source)) {
        blocked[key] = 'Changed';
        continue;
      }
      for (final field in LayerField.values) {
        final id = field == LayerField.mute ? 'muted' : field.name;
        if (!data.containsKey(id)) continue;
        final value = field.parse(data[id]);
        if (value == null) return unavailable;
        if (!_layerInputAvailable(strip, field) ||
            field == LayerField.fader && engine.clientPolicy?.allowsFader(value.value) == false) {
          continue;
        }
        live[key] = input;
        (choices[field] ??= {})[key] = (
          action: (strip: key, field: field, target: value),
          name: origin.name,
          source: origin.source,
          partner: null,
          shared: false,
        );
      }
      if (!live.containsKey(key)) blocked[key] = 'Unavailable';
    }

    bool available(String key, LayerField field) {
      final strip = engine.strips.where((s) => s.key == key).singleOrNull;
      final input = live[key];
      return strip != null &&
          input != null &&
          _layerInputAvailable(strip, field) &&
          _layerIdentityMatches(strip, input.name, input.source);
    }

    bool canMap(LayerField field, String from, String to) {
      final saved = choices[field]?[from];
      if (saved == null ||
          revision != _remapRevision ||
          !current() ||
          !available(from, field) ||
          !available(to, field)) {
        return false;
      }
      if (field == LayerField.fader &&
          engine.clientPolicy?.allowsFader(saved.action.target.value) == false) {
        return false;
      }
      // A self-map must also pass the original provider's selector check.
      return to != from ||
          (sameLayout[field]?.contains(saved) == true &&
              saved.name == live[to]!.name &&
              saved.source == live[to]!.source);
    }

    // A lone changed input cannot be its own destination. Do not offer
    // a control whose only choice would be Skip.
    for (final entry in choices.entries) {
      entry.value.removeWhere((from, _) => !live.keys.any((to) => canMap(entry.key, from, to)));
    }
    choices.removeWhere((_, rows) => rows.isEmpty);
    final shown = Map<String, String>.unmodifiable(blocked);
    final count = math.min(limit, live.length);
    if (count == 0 || choices.isEmpty) {
      return SceneRemapMenu.disabled('All inputs are linked or in a group.', shown);
    }
    return SceneRemapMenu(
      Map.unmodifiable(
        choices.map((field, rows) => MapEntry(field, List<SavedInput>.unmodifiable(rows.values))),
      ),
      List.unmodifiable(live.values),
      shown,
      count,
      canMap,
      (field, mapping) {
        final rows = choices[field];
        bool valid() => mapping.entries.every((entry) => canMap(field, entry.key, entry.value));
        if (rows == null ||
            mapping.isEmpty ||
            mapping.length > count ||
            mapping.values.toSet().length != mapping.length ||
            !valid()) {
          return null;
        }
        final selection = <String, SavedInput>{};
        final origins = <String, SceneRemapTarget>{};
        for (final entry in rows.entries) {
          final from = entry.key, to = mapping[from];
          if (to == null) continue;
          final origin = entry.value, input = live[to]!;
          origins[to] = (strip: from, name: origin.name, source: origin.source);
          selection[to] = (
            action: (strip: to, field: field, target: origin.action.target),
            name: input.name,
            source: input.source,
            partner: null,
            shared: false,
          );
        }
        return _SceneRecallHandle(
          this,
          scene,
          Map.unmodifiable(selection),
          valid,
          origins: Map.unmodifiable(origins),
        );
      },
    );
  }
}
