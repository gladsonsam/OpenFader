part of 'app_store.dart';

abstract interface class _AppStoreMixCopyContract
    implements MonitorPresetStore {
  void _receiveMixCopy(Map<String, dynamic> frame);
  bool _observeMixCopy(Map<String, dynamic> frame);
  void _pollMixCopy(double now);
  void _interruptMixCopy();
  bool _mixCopyCommandAllowed(Map command);
}

typedef _MixScope = ({
  String driver,
  String writer,
  String client,
  String source,
  int session,
  int epoch,
  int access,
  int library,
  int layer,
});

class _MixRequest {
  final _MixScope scope;
  final String id, operation, payload;
  final double deadline;
  final done = Completer<Map<String, dynamic>>();
  _MixRequest(this.scope, this.id, this.operation, this.payload, this.deadline);
}

mixin _AppStoreMixCopy on _AppStoreContext {
  _MixRequest? _copyRequest;
  _MixScope? _copyOwner;
  MixCopyMenu? _copyMenu;
  MixCopyPreview? _copyPreview;
  final _copyWatch = <int, Map<String, Object?>>{};
  MixCopyPreview? _applyingCopy;
  String? _copyToken;
  int _copySequence = 0;
  int _copyReviewRevision = 0;
  double? _copyDeadline;
  bool _monitorForeground = true;
  int _monitorVisibility = 0;

  // Start before the round trip. The engine's one-minute window remains
  // authoritative, including after a delayed or interrupted app poll.
  double get _monitorReviewDeadline => _nowMs() + 55000;

  void monitorVisibilityChanged(bool foreground) {
    if (_monitorForeground == foreground) return;
    _monitorForeground = foreground;
    _draftVisibilityChanged(foreground);
    if (foreground) return;
    cancelGainFaders();
    cancelChannelProcessing();
    _monitorVisibility++;
    // Keep in-flight requests for their original, correlated receipts.
    // Suspension must not retransmit a write or issue a second Stop.
    if (_applyingCopy case final active?) stopMixCopy(active);
    if (_copyMenu case final menu?) clearMixPreview(menu);
    _interruptLocalGroups();
    _suspendMonitorGroup();
    _suspendSendTaps();
    notifyListeners();
  }

  _MixScope? get _mixScope {
    final prefs = PrefsService.instance;
    final epoch = engine.syncEpoch;
    if (!engine.connected ||
        !engine.capsReady ||
        _busId.startsWith('solo:') ||
        epoch == null ||
        engine.clientId.isEmpty ||
        !prefs.loaded ||
        prefs.accessSaving) {
      return null;
    }
    return (
      driver: engine.driver,
      writer: engine.clientId,
      client: _clientId,
      session: engine.session,
      epoch: epoch,
      access: controlAccessEpoch,
      library: _libraryGeneration,
      layer: mixerLayerRevision,
      source: _processingTargetForAccessBus(_busId),
    );
  }

  bool _mixMemberAvailable(String key) {
    if (!accessTargetAllowed(key)) return false;
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    if (strip == null) return false;
    final lock = engine.locks[strip.ch];
    return lock == null || lock == engine.clientId;
  }

  List<String> _mixMembers(String key) {
    for (final control in engine.destinationControls) {
      if ((control.surface != 'bus_link' &&
              control.surface != 'bus_link_state') ||
          !control.members.contains(key)) {
        continue;
      }
      if (!control.available ||
          control.authority != 'verified' ||
          _destinationHasPending(control.target)) {
        return const [];
      }
      if (control.value == 1) return control.members;
      return control.value == 0 ? [key] : const [];
    }
    // Other mixers have a link of their own for each pair of buses.
    final ch = engine.strips.where((s) => s.key == key).firstOrNull?.ch;
    final pair = engine.stereoPairs.where((p) => p.contains(ch)).firstOrNull;
    if (pair == null ||
        !engine.supportedParams.contains('link') ||
        !_stripParamApplies(pair.first, 'link')) {
      return [key];
    }
    if (pair.any((member) => ps.isPending(_maps, member, 'link'))) {
      return const [];
    }
    return switch (settingOf(pair.first, 'link')) {
      true => [
        for (final member in pair)
          for (final strip in engine.strips)
            if (strip.ch == member) strip.key,
      ],
      false => [key],
      _ => const [],
    };
  }

  String _mixLabel(String key) {
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    final label = strip == null ? null : captureNameTarget(strip.ch)?.label;
    return label ?? plainKey(key);
  }

  String _mixStripLabel(String key) {
    final strip = engine.strips.where((s) => s.key == key).firstOrNull;
    if (strip == null) return plainKey(key);
    final family = _presetFamily(strip.ch);
    final first = family?['first'];
    if (family?['kind'] == 'in' &&
        first is int &&
        engine.topology.where((f) => f['kind'] == 'in').length == 1) {
      return '${strip.ch - first + 1}';
    }
    return _mixLabel(key);
  }

  /// Number and name of a strip, for a list of all of them.
  String stripTitle(Strip strip) {
    final id = _mixStripLabel(strip.key), name = strip.name.trim();
    return name.isEmpty || name.toLowerCase() == id.toLowerCase()
        ? id
        : '$id  $name';
  }

  /// The sends to a mix as the provider describes them, or null where they are
  /// not the ones that the faders of this mix move.
  MixCopyFields? _mixFields(String key, Map parts) {
    String? part(String leaf) => switch (parts[leaf]) {
      final String field when engine.supportedParams.contains(field) => field,
      _ => null,
    };
    final level = part('level');
    if (level == null) return null;
    final fields = (
      level: level,
      on: part('on'),
      pan: part('pan'),
      tap: part('tap'),
    );
    return _mixFieldsCurrent(key, fields) ? fields : null;
  }

  bool _mixFieldsCurrent(String key, MixCopyFields? fields) {
    final route = _routes[key];
    return fields != null &&
        route != null &&
        route.target == key &&
        route.level == fields.level &&
        [
          fields.level,
          ?fields.on,
          ?fields.pan,
          ?fields.tap,
        ].every(engine.supportedParams.contains);
  }

  @override
  Future<MixCopyMenu?> inspectMixCopy() async {
    final scope = _mixScope;
    if (!_monitorForeground ||
        scope == null ||
        _copyRequest != null ||
        !_mixMemberAvailable(scope.source)) {
      return null;
    }
    _interruptMixCopy();
    final result = await _requestMix(scope, 'inspect');
    if (scope != _mixScope || result['status'] != 'available') return null;
    final caps = result['capabilities'];
    if (caps is! Map) return null;
    final live = caps['live'] == true, parts = caps['parts'];
    if (parts is! List || !live && caps['destination_mute'] != true) {
      return null;
    }
    List<String>? keys(Object? value) =>
        value is List &&
            value.isNotEmpty &&
            value.every((v) => v is String && v.isNotEmpty) &&
            value.toSet().length == value.length
        ? List<String>.unmodifiable(value)
        : null;
    final sources = keys(caps['sources']);
    final targets = keys(caps['destinations']);
    final participants = keys(caps['strips']);
    final off = caps['off_db'];
    final min = caps['min_db'], max = caps['max_db'], pan = caps['pan_range'];
    if (sources == null ||
        !sources.contains(scope.source) ||
        targets == null ||
        participants == null ||
        off is! num ||
        !off.isFinite ||
        min is! num ||
        max is! num ||
        !min.isFinite ||
        !max.isFinite ||
        max <= min) {
      return null;
    }
    (double, double)? panRange;
    if (pan is List &&
        pan.length == 2 &&
        pan.every((v) => v is num && v.isFinite)) {
      panRange = ((pan.first as num).toDouble(), (pan.last as num).toDouble());
      if (panRange.$1 >= panRange.$2) return null;
    } else if (pan != null) {
      return null;
    }
    final labels = <String, String>{};
    final names = <String, String>{};
    final counts = <String, int>{};
    for (final bus in busRows) {
      final name = bus.name.trim();
      final folded = name.toLowerCase();
      counts[folded] = (counts[folded] ?? 0) + 1;
      final key = _processingTargetForAccessBus(bus.id);
      if ((!sources.contains(key) && !targets.contains(key)) ||
          !_mixMemberAvailable(key)) {
        continue;
      }
      if (name.isNotEmpty) names[key] = name;
      final label = _mixLabel(key);
      labels[key] =
          name.isEmpty ||
              name.toLowerCase() == label.toLowerCase() ||
              label.toLowerCase().startsWith('${name.toLowerCase()} ')
          ? label
          : '$label · $name';
    }
    final from = _mixMembers(scope.source);
    if (from.isEmpty || !from.every(labels.containsKey)) return null;
    final fields = <String, MixCopyFields>{
      for (final row in parts)
        if (row is Map && targets.contains(row['key']))
          row['key'] as String: ?_mixFields(row['key'] as String, row),
    };
    final destinations = <String>[];
    final mixes = <String, List<String>>{scope.source: List.unmodifiable(from)};
    for (final key in targets) {
      final members = _mixMembers(key);
      if (members.isEmpty ||
          key != members.first ||
          members.any(from.contains) ||
          !members.every(fields.containsKey) ||
          !members.every(labels.containsKey)) {
        continue;
      }
      destinations.add(key);
      mixes[key] = List.unmodifiable(members);
    }
    final layout = caps['preset_layout'];
    final stereo = _sendStereoMode(_routes[scope.source]?.destination);
    final presetLayout =
        layout is String &&
            layout.trim().isNotEmpty &&
            targets.contains(scope.source) &&
            stereo != null &&
            (!stereo || panRange != null && fields[from.first]?.pan != null) &&
            from.every(fields.containsKey) &&
            participants.every(_mixMemberAvailable)
        ? layout
        : null;
    if (destinations.isEmpty && presetLayout == null) return null;
    _copyOwner = scope;
    return _copyMenu = MixCopyMenu(
      source: scope.source,
      labels: Map.unmodifiable(labels),
      uniqueNames: Map.unmodifiable({
        for (final entry in names.entries)
          if (counts[entry.value.toLowerCase()] == 1) entry.key: entry.value,
      }),
      mixes: Map.unmodifiable(mixes),
      destinations: List.unmodifiable(destinations),
      participants: participants,
      minDb: min.toDouble(),
      maxDb: max.toDouble(),
      offDb: off.toDouble(),
      fields: Map.unmodifiable(fields),
      panRange: panRange,
      live: live,
      presetLayout: presetLayout,
      presetStereo: presetLayout == null ? null : stereo,
    );
  }

  @override
  bool mixCopyCurrent(MixCopyMenu menu) =>
      identical(_copyMenu, menu) &&
      _copyOwner != null &&
      _copyOwner == _mixScope &&
      _mixMemberAvailable(menu.source);

  Set<String> _contributionFields(MixCopyMenu menu, Iterable<String> outputs) {
    final slots = <int>{for (final key in outputs) ?_routes[key]?.slot};
    final controls = <String>{
      for (final key in outputs)
        if (menu.fields[key] case final fields?) ...[
          fields.level,
          ?fields.on,
          ?fields.pan,
          ?fields.tap,
        ] else ...[
          'fader',
          'pan',
        ],
    };
    for (final id in engine.supportedParams) {
      final send = _SendContext._sendId.firstMatch(id);
      if (send != null && slots.contains(int.tryParse(send[1]!))) {
        controls.add(id);
      }
    }
    return controls;
  }

  // Capture and recall both cover the entire mix. A queued tap, link
  // or contributor edit is not yet visible to the engine's desk preflight.
  void _checkPresetControls(MixCopyMenu menu) {
    final controls = _contributionFields(menu, menu.mixes[menu.source]!);
    for (final key in menu.participants) {
      final ch = engine.strips.firstWhere((s) => s.key == key).ch;
      if (const [
            'link',
            'source',
            'name',
            'mute',
          ].any((id) => ps.isPending(_maps, ch, id)) ||
          controls.any(
            (id) =>
                ps.isPending(_maps, ch, id) || _presetEditingBlocked(ch, id),
          )) {
        throw const MixCopyException('The last send change is still on its way.');
      }
    }
  }

  // A peer change can withdraw Apply, but cached values cannot approve
  // writes. The engine still checks the complete live plan on dispatch.
  void _watchMix(MixCopyPreview preview) {
    final outputs = {...preview.from, ...preview.to};
    final levels = _contributionFields(preview.menu, outputs);
    const identity = {'name', 'link', 'source', 'mute', 'muted'};
    final fields = {...identity, ...levels};
    final inputs = {for (final row in preview.rows) row.key};
    for (final strip in engine.strips) {
      if (!inputs.contains(strip.key) && !outputs.contains(strip.key)) continue;
      final controls = inputs.contains(strip.key) ? fields : identity;
      final values = _maps.confirmed[strip.ch];
      _copyWatch[strip.ch] = {for (final id in controls) id: values?[id]};
    }
  }

  @override
  bool _observeMixCopy(Map<String, dynamic> frame) {
    final preview = _copyPreview;
    if (preview == null) return false;
    final fields = _copyWatch[frame['ch']];
    if (fields == null) return false;
    bool changed(Object? id) {
      if (id is! String || !fields.containsKey(id)) return false;
      final prior = fields[id], now = _maps.confirmed[frame['ch']]?[id];
      if (prior == now) return false;
      if (prior is num && now is num) {
        final before = SendReceipt.number(prior);
        if (before != null && before == SendReceipt.number(now)) return false;
      }
      return true;
    }

    final conflict = switch (frame['type']) {
      'param' => changed(frame['field']),
      'params' when frame['values'] is Map => (frame['values'] as Map).keys.any(
        changed,
      ),
      'param_invalidated' when frame['fields'] is List =>
        (frame['fields'] as List).any(fields.containsKey),
      _ => false,
    };
    if (conflict) clearMixPreview(preview.menu);
    return conflict;
  }

  void _checkMixPreview(MixCopyPreview preview) {
    if (!mixCopyCurrent(preview.menu) ||
        (preview.isPreset
            ? !monitorPresetsCurrent(preview.menu) ||
                  preview.menu.source != preview.destination ||
                  !listEquals(preview.menu.participants, [
                    for (final row in preview.rows) row.key,
                  ])
            : !listEquals(_mixMembers(preview.menu.source), preview.from)) ||
        !listEquals(_mixMembers(preview.destination), preview.to) ||
        preview.to.any(
          (key) => !_mixFieldsCurrent(key, preview.menu.fields[key]),
        ) ||
        ![
          ...preview.from,
          ...preview.to,
          for (final row in preview.rows) row.key,
        ].every(_mixMemberAvailable)) {
      throw const MixCopyException(
        'Mix or access changed. Open the picker again.',
      );
    }
    if (preview.isPreset) _checkPresetControls(preview.menu);
    for (final key in preview.menu.live ? const <String>[] : preview.to) {
      final ch = engine.strips.firstWhere((s) => s.key == key).ch;
      if (_maps.pending.containsKey(ps.pendingKey(ch, 'mute'))) {
        throw const MixCopyException('The mute is still on its way. Review again.');
      }
      if (preview.needsMute &&
          (engine.clientPolicy?.allowMain == false ||
              !_accessParamAllowed(ch, 'mute'))) {
        throw const MixCopyException('Mute the mix first.');
      }
    }
    for (final row in preview.rows) {
      final ch = engine.strips.firstWhere((s) => s.key == row.key).ch;
      for (final leaf in MixCopyLeaf.values.where(row.changed)) {
        final fields = {
          for (final key in preview.to) ?leaf.of(preview.menu.fields[key]!),
        };
        if (fields.any((id) => ps.isPending(_maps, ch, id))) {
          throw const MixCopyException('A send change is still on its way. Review again.');
        }
        if (leaf == MixCopyLeaf.tap &&
            !fields.every((id) => _accessParamAllowed(ch, id))) {
          throw const MixCopyException(
            'Pre and post are limited on this device.',
          );
        }
      }
    }
    if (preview.rows.any((row) => row.panChanged) &&
        !accessFamilyAllowed(AccessFamily.pan)) {
      throw const MixCopyException(
        'This copy changes pan, which is limited on this device.',
      );
    }
  }

  @override
  void clearMixPreview(MixCopyMenu menu) {
    if (!identical(_copyMenu, menu)) return;
    _copyReviewRevision++;
    _copyPreview = null;
    _copyWatch.clear();
    _copyToken = null;
    _copyDeadline = null;
  }

  // A preset review opens over the same menu. Closing it must retire
  // pending disk and mixer reads as well as any already issued permit.
  int _beginMixReview(MixCopyMenu menu) {
    if (!_monitorForeground || !mixCopyCurrent(menu)) {
      throw const MixCopyException('Mix changed. Reopen the picker.');
    }
    clearMixPreview(menu);
    return _copyReviewRevision;
  }

  void _checkMixRead(int revision) {
    if (!_monitorForeground || _copyReviewRevision != revision) {
      throw const MixCopyException('Review expired.');
    }
  }

  @override
  bool mixPreviewCurrent(MixCopyPreview preview) =>
      _monitorForeground &&
      identical(preview, _copyPreview) &&
      _copyToken != null &&
      _copyDeadline != null &&
      _nowMs() < _copyDeadline! &&
      mixCopyCurrent(preview.menu);

  @override
  Future<MixCopyPreview> previewMixCopy(
    MixCopyMenu menu,
    String destination, {
    Set<String>? strips,
  }) async {
    final revision = _beginMixReview(menu);
    final ordered = strips == null
        ? menu.participants
        : menu.participants.where(strips.contains).toList(growable: false);
    if (!mixCopyCurrent(menu) ||
        !menu.destinations.contains(destination) ||
        !_mixMemberAvailable(destination) ||
        ordered.isEmpty ||
        (strips != null && ordered.length != strips.length) ||
        !ordered.every(_mixMemberAvailable)) {
      throw const MixCopyException(
        'Mix unavailable. Check strip locks and access.',
      );
    }
    final deadline = _monitorReviewDeadline;
    final result = await _requestMix(
      _copyOwner!,
      'preview',
      destination: destination,
      strips: ordered,
    );
    _checkMixRead(revision);
    if (!mixCopyCurrent(menu) || result['status'] != 'preview') {
      throw MixCopyException(
        result['message'] is String
            ? plainMessage(result['message'] as String)
            : 'Could not read the mix.',
      );
    }
    final preview = MixCopyPreview.parse(
      menu,
      destination,
      result,
      strips: ordered,
      label: _mixStripLabel,
    );
    return _rememberMixPreview(preview, result, deadline);
  }

  MixCopyPreview _rememberMixPreview(
    MixCopyPreview preview,
    Map<String, dynamic> result,
    double deadline,
  ) {
    _checkMixPreview(preview);
    clearMixPreview(preview.menu);
    if (preview.changes > 0) {
      final id = result['preview_id'];
      if (id is! String || id.isEmpty || id.length > 128) {
        throw const MixCopyException('The mixer did not confirm the mix. Check the mixer.');
      }
      if (deadline <= _nowMs()) throw const MixCopyException('Review expired.');
      _copyToken = id;
      _copyDeadline = deadline;
      _copyPreview = preview;
      _watchMix(preview);
    }
    return preview;
  }

  @override
  Future<void> applyMixCopy(MixCopyPreview preview) async {
    _checkMixPreview(preview);
    final token = _copyToken;
    if (token == null || !mixPreviewCurrent(preview)) {
      throw const MixCopyException('Review expired.');
    }
    clearMixPreview(preview.menu);
    final result = await _requestMix(
      _copyOwner!,
      'apply',
      destination: preview.destination,
      strips: preview.isPreset
          ? null
          : [for (final row in preview.rows) row.key],
      token: token,
      applying: preview,
    );
    if (result['status'] == 'rejected' || result['status'] == 'unsupported') {
      throw MixCopyException(
        result['message'] is String
            ? plainMessage(result['message'] as String)
            : 'The review changed. Review again.',
      );
    }
    final unconfirmed = preview.menu.live
        ? 'Unconfirmed. Check the sends of the mix.'
        : 'Unconfirmed. Check the mix mute and sends.';
    try {
      _checkMixPreview(preview);
    } on MixCopyException {
      throw MixCopyException(unconfirmed);
    }
    final progress = result['progress'];
    if (result['status'] == 'verified' &&
        preview.matchesProgress(progress, complete: true)) {
      final to = preview.menu.shortTitle(preview.to);
      if (!preview.isPreset) {
        _noteUndoSends(
          'copy to $to',
          preview.undoSends,
          muted: preview.needsMute ? preview.to : const [],
        );
      }
      return;
    }
    if (result['status'] == 'uncertain') {
      final observations = preview.interrupted(progress);
      if (observations.isNotEmpty) {
        final count = observations.where((entry) => entry.verified).length;
        throw MixCopyException(
          '$count/${preview.changes} read back. Check '
          '${preview.menu.live ? 'the sends' : 'mute and sends'}.',
          observations: observations,
        );
      }
    }
    throw MixCopyException(unconfirmed);
  }

  Future<Map<String, dynamic>> _requestMix(
    _MixScope scope,
    String operation, {
    String? destination,
    List<String>? strips,
    String? token,
    Map<String, dynamic>? preset,
    MixCopyPreview? applying,
  }) {
    if (!_monitorForeground || _copyRequest != null || scope != _mixScope) {
      throw const MixCopyException('Mixer busy or disconnected.');
    }
    final id =
        'mix-${DateTime.now().microsecondsSinceEpoch}-${++_copySequence}';
    final payload = jsonEncode({
      'cmd': 'mix_copy',
      'request_id': id,
      'driver': scope.driver,
      'epoch': scope.epoch,
      'operation': operation,
      'strips': ?strips,
      'destination': ?destination,
      'preset': ?preset,
      if (operation == 'preview' ||
          operation == 'apply' && applying?.isPreset == false)
        'source': scope.source,
      'preview_id': ?token,
      if (operation == 'apply' && applying?.needsMute == true)
        'mute_destination': true,
    });
    _applyingCopy = applying;
    final request = _copyRequest = _MixRequest(
      scope,
      id,
      operation,
      payload,
      _nowMs() + 20000 + (applying?.changes ?? 0) * 1000,
    );
    unawaited(
      _command(scope.client, payload).catchError((Object _) {
        if (identical(_copyRequest, request)) _interruptMixCopy();
      }),
    );
    return request.done.future;
  }

  @override
  bool _mixCopyCommandAllowed(Map command) {
    final request = _copyRequest;
    if (!_monitorForeground ||
        request == null ||
        request.scope != _mixScope ||
        jsonEncode(command) != request.payload) {
      return false;
    }
    if (request.operation != 'apply') return true;
    final preview = _applyingCopy;
    if (preview == null) return false;
    try {
      _checkMixPreview(preview);
      return true;
    } on MixCopyException {
      return false;
    }
  }

  @override
  void _receiveMixCopy(Map<String, dynamic> frame) {
    final req = _copyRequest;
    if (req == null ||
        frame['request_id'] != req.id ||
        frame['driver'] != req.scope.driver ||
        frame['epoch'] is! int ||
        frame['epoch'] != req.scope.epoch ||
        frame['operation'] != req.operation) {
      return;
    }
    final result = frame['result'];
    if (_nowMs() >= req.deadline ||
        _mixScope != req.scope ||
        result is! Map<String, dynamic>) {
      _interruptMixCopy();
      return;
    }
    _copyRequest = null;
    _applyingCopy = null;
    req.done.complete(result);
  }

  @override
  void _pollMixCopy(double now) {
    final req = _copyRequest;
    if (req != null && (now >= req.deadline || req.scope != _mixScope) ||
        _copyOwner != null && _copyOwner != _mixScope) {
      _interruptMixCopy();
    } else if (_copyDeadline != null && now >= _copyDeadline!) {
      clearMixPreview(_copyMenu!);
      notifyListeners();
    }
  }

  @override
  void closeMixCopy(MixCopyMenu menu) {
    if (identical(menu, _copyMenu)) _interruptMixCopy();
  }

  @override
  void stopMixCopy(MixCopyPreview preview) {
    final req = _copyRequest;
    if (!identical(preview, _applyingCopy) ||
        req == null ||
        req.operation != 'apply') {
      return;
    }
    _applyingCopy = null;
    // Revoke once, keeping the original request for its verified counts.
    unawaited(
      _api
          .cmd(
            req.scope.client,
            jsonEncode({'cmd': 'native_library_cancel', 'request_id': req.id}),
          )
          .catchError((Object _) {}),
    );
  }

  @override
  void _interruptMixCopy() {
    final active = _applyingCopy;
    if (active != null) stopMixCopy(active);
    if (_copyMenu case final menu?) clearMixPreview(menu);
    _copyOwner = null;
    _copyMenu = null;
    final req = _copyRequest;
    if (req == null) return;
    _copyRequest = null;
    req.done.complete({'status': 'uncertain'});
  }
}
