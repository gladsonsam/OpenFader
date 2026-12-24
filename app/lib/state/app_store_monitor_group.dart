part of 'app_store.dart';

abstract interface class _AppStoreMonitorGroupContract
    implements MonitorGroupStore {
  _MusicianTargets get _musicianTargets;
  void _receiveMonitorGroup(Map<String, dynamic> frame);
  void _pollMonitorGroup(double now);
  void _interruptMonitorGroup();
  void _suspendMonitorGroup();
  bool _monitorCommandAllowed(Map command);
}

// Reuse the mix picker's epoch, canonical output membership and local
// access checks. This flow has its own request and one-use move permit.
mixin _AppStoreMonitorGroups
    on
        _AppStoreContext,
        _AppStoreMixCopy,
        _AppStoreStrips,
        _AppStoreLayerActions,
        _AppStoreLocalGroups {
  _MixRequest? _groupRequest;
  _MixScope? _groupOwner;
  MonitorGroupMenu? _groupMenu;
  MonitorGroupCapture? _groupCapture, _movingGroup;
  String? _groupPermit;
  double? _groupDeadline;
  Completer<void>? _groupExpiry;
  int _groupSequence = 0;

  @override
  Future<MonitorGroupMenu?> inspectMonitorGroups() async {
    final scope = _mixScope;
    if (!_monitorForeground ||
        scope == null ||
        !sendsOnFaders ||
        _mixRoute == null ||
        !_hasFaderLaw ||
        _groupRequest != null ||
        engine.linkIp.isEmpty ||
        engine.model.isEmpty) {
      return null;
    }
    final outputs = _mixMembers(scope.source);
    final asked =
        _sharesEachMix &&
            outputs.isNotEmpty &&
            outputs.every(_mixMemberAvailable)
        ? _askShared(_ownerOf(scope), _hostMix(outputs), sends: true)
        : null;
    final result = await _requestMonitor(scope, 'inspect');
    // With an error the groups of this device are used, as without a host.
    if (asked != null && await asked == null) return null;
    final caps = result['capabilities'];
    if (scope != _mixScope || result['status'] != 'available' || caps is! Map) {
      return null;
    }
    final destinations = caps['destinations'], keys = caps['strips'];
    final min = caps['min_db'], max = caps['max_db'];
    if (destinations is! List ||
        outputs.isEmpty ||
        !listEquals(outputs, _mixMembers(scope.source)) ||
        !outputs.contains(scope.source) ||
        outputs.toSet().length != outputs.length ||
        !outputs.every(
          (key) => destinations.contains(key) && _mixMemberAvailable(key),
        ) ||
        keys is! List ||
        keys.isEmpty ||
        keys.length > 256 ||
        keys.toSet().length != keys.length ||
        !keys.every((key) => key is String && key.isNotEmpty) ||
        min is! num ||
        max is! num ||
        !min.isFinite ||
        !max.isFinite ||
        min >= max) {
      return null;
    }
    final fields = <String, String>{};
    for (final key in outputs) {
      final route = _routes[key];
      if (route == null ||
          route.target != key ||
          route.level.isEmpty ||
          fields.containsValue(route.level)) {
        return null;
      }
      fields[key] = route.level;
    }
    final names = <String, String>{};
    final identities = <String, String>{};
    final byChannel = <int, String>{};
    for (final key in keys.cast<String>()) {
      final strip = engine.strips.where((s) => s.key == key).firstOrNull;
      if (strip == null || !isMixerStripVisible(strip)) continue;
      identities[key] = _mixStripLabel(key);
      names[key] = engine.givenName(strip);
      byChannel[strip.ch] = key;
    }
    if (names.isEmpty) return null;
    final groups = <String, List<String>>{};
    for (final pair in engine.stereoPairs) {
      if (!pair.every(
        (ch) =>
            byChannel.containsKey(ch) &&
            engine.valueCurrent(ch, 'link') &&
            engine.params[ch]?['link'] == true &&
            !ps.isPending(_maps, ch, 'link'),
      )) {
        continue;
      }
      final members = List<String>.unmodifiable(
        pair.map((ch) => byChannel[ch]!),
      );
      for (final member in members) {
        groups[member] = members;
      }
    }
    return MonitorGroupMenu(
      owner: (scope, engine.model, engine.linkIp),
      destination: scope.source,
      title: outputs.map(_mixLabel).join(' + '),
      outputs: List.unmodifiable(outputs),
      fields: Map.unmodifiable(fields),
      identities: Map.unmodifiable(identities),
      names: Map.unmodifiable(names),
      sharedLevels: caps['shared_levels'] == true,
      levelGroups: Map.unmodifiable(groups),
      minDb: min.toDouble(),
      maxDb: max.toDouble(),
    );
  }

  @override
  bool monitorGroupsCurrent(MonitorGroupMenu menu) =>
      menu.owner == (_mixScope, engine.model, engine.linkIp) &&
      sendsOnFaders &&
      _mixRoute?.target == menu.destination &&
      listEquals(menu.outputs, _mixMembers(menu.destination)) &&
      menu.outputs.every(
        (key) =>
            _mixMemberAvailable(key) && _routes[key]?.level == menu.fields[key],
      );

  @override
  bool monitorMemberAvailable(MonitorGroupMenu menu, String key) {
    final keys = menu.levelScope(key);
    final linked = keys.length > 1;
    if (linked && !menu.sharedLevels) return false;
    for (final member in keys) {
      if (!menu.identities.containsKey(member) ||
          !_mixMemberAvailable(member)) {
        return false;
      }
      final strip = engine.strips.where((s) => s.key == member).firstOrNull;
      if (strip == null ||
          !isMixerStripVisible(strip) ||
          !canEditMixerFader(strip.ch)) {
        return false;
      }
      final pair = engine.stereoPairs
          .where((p) => p.contains(strip.ch))
          .firstOrNull;
      if (pair != null &&
          pair.any(
            (ch) =>
                !engine.valueCurrent(ch, 'link') ||
                engine.params[ch]?['link'] != linked ||
                ps.isPending(_maps, ch, 'link'),
          )) {
        return false;
      }
      if (linked &&
          (pair == null ||
              !listEquals(
                pair
                    .map(
                      (ch) => engine.strips
                          .where((s) => s.ch == ch)
                          .firstOrNull
                          ?.key,
                    )
                    .toList(),
                keys,
              ))) {
        return false;
      }
      if (!menu.fields.values.every(
        (field) =>
            _stripParamApplies(strip.ch, field) &&
            _accessParamAllowed(strip.ch, field) &&
            !_presetEditingBlocked(strip.ch, field),
      )) {
        return false;
      }
    }
    return true;
  }

  String _monitorScopeKey(MonitorGroupMenu menu) {
    if (!monitorGroupsCurrent(menu)) {
      throw const MonitorGroupException('Mix changed. Reopen groups.');
    }
    // Use the physical output set so a linked pair has the same saved
    // groups from either side, and never inherits a mono bus's groups.
    return MixerScopes.groupKey(
        [engine.driver, engine.model, mixerScope, menu.outputs]);
  }

  /// How the host names a mix, the same from either side of a linked pair.
  String _hostMix(List<String> outputs) => ([...outputs]..sort()).join('+');

  /// Null when no host keeps the groups of this mix.
  _SharedGroups? _hostGroups(MonitorGroupMenu menu) {
    final shared = _mixShared;
    return shared != null &&
            _mixSharedFor == _mixScope &&
            shared.destination == _hostMix(menu.outputs)
        ? shared
        : null;
  }

  @override
  List<MonitorGroup> monitorGroups(MonitorGroupMenu menu) {
    final key = _monitorScopeKey(menu);
    final own = PrefsService.instance.monitorGroups(key);
    final shared = _hostGroups(menu);
    if (shared == null) return own;
    return List.unmodifiable([
      ...shared.groups,
      for (final group in _unshared(key, own, shared))
        if (!shared.has(group.id)) group,
    ]);
  }

  static const _monitorGroupChanged = MonitorGroupException(
    'Group changed. Reopen groups.',
  );
  static const _notYourGroups = MonitorGroupException(
    'You may not change shared groups',
  );

  @override
  bool mayShareMonitorGroups(MonitorGroupMenu menu) =>
      _hostGroups(menu) != null && _mayChangeShared;

  @override
  bool canEditMonitorGroup(MonitorGroupMenu menu, MonitorGroup group) =>
      _mayChangeShared || _hostGroups(menu)?.has(group.id) != true;

  @override
  bool isUnsharedMonitorGroup(MonitorGroupMenu menu, MonitorGroup group) =>
      _hostGroups(menu)?.has(group.id) == false;

  @override
  List<MonitorGroup> monitorGroupsToShare(MonitorGroupMenu menu) {
    final shared = _hostGroups(menu);
    if (shared == null || !_mayChangeShared) return const [];
    final key = _monitorScopeKey(menu);
    final kept = PrefsService.instance.groupsDecided(key)[''];
    return [
      for (final group in _unshared(
        key,
        PrefsService.instance.monitorGroups(key),
        shared,
      ))
        if (!shared.has(group.id) && kept?.contains(group.id) != true) group,
    ];
  }

  Future<_SharedGroups> _writeMixGroup(
    MonitorGroupMenu menu,
    Map<String, Object> change,
  ) {
    final scope = _mixScope, shared = _hostGroups(menu);
    if (scope == null || shared == null) throw _monitorGroupChanged;
    // One at a time: a second one would take the answer of the first.
    if (_sharedAsk != null) throw const MonitorGroupException('Mixer busy.');
    return _writeShared(
      _ownerOf(scope),
      shared.destination,
      shared,
      {'change': change},
      sends: true,
    );
  }

  @override
  Future<void> shareMonitorGroups(
    MonitorGroupMenu menu,
    List<MonitorGroup> groups, {
    required bool share,
  }) async {
    final key = _monitorScopeKey(menu);
    final own = PrefsService.instance.monitorGroups(key);
    if (groups.isEmpty) return;
    if (!mayShareMonitorGroups(menu)) throw _notYourGroups;
    if (!groups.every(
      (group) => own.any(group.matches) && isUnsharedMonitorGroup(menu, group),
    )) {
      throw _monitorGroupChanged;
    }
    if (!share) return _saveDecided(key, '', groups);
    _interruptMonitorGroup();
    for (final group in groups) {
      final names = {
        for (final other in _hostGroups(menu)?.groups ?? const <MonitorGroup>[])
          other.name.trim().toLowerCase(),
      };
      final saved = await _writeMixGroup(menu, {
        'save': MonitorGroup(
          id: group.id,
          name: _AppStoreLocalGroups._freeName(group.name.trim(), names),
          strips: group.strips,
          pairs: group.pairs,
        ),
      });
      await _saveDecided(key, saved.list, [group]);
    }
  }

  @override
  Future<void> saveMonitorGroup(
    MonitorGroupMenu menu,
    MonitorGroup group, {
    MonitorGroup? before,
    bool remove = false,
  }) async {
    final key = _monitorScopeKey(menu);
    final all = monitorGroups(menu), shared = _hostGroups(menu);
    // Another device can have changed it since it was shown.
    final now = all.where((other) => other.id == group.id).firstOrNull;
    if (before == null ? now != null : now?.matches(before) != true) {
      throw _monitorGroupChanged;
    }
    if (!remove) {
      final name = group.name.trim().toLowerCase();
      if (!group.valid ||
          all.any(
            (other) =>
                other.id != group.id &&
                other.name.trim().toLowerCase() == name,
          )) {
        throw const MonitorGroupException(
          'Choose a unique group name and members.',
        );
      }
      if (now?.matches(group) == true) return;
      _checkGroup(menu, group, saved: false);
    }
    final toHost =
        shared != null &&
        (shared.has(group.id) || before == null && _mayChangeShared);
    if (toHost && !_mayChangeShared) throw _notYourGroups;
    _interruptMonitorGroup();
    if (toHost) {
      await _writeMixGroup(
        menu,
        remove ? {'remove': group.id} : {'save': group},
      );
    } else {
      final own = [...PrefsService.instance.monitorGroups(key)];
      final at = own.indexWhere((other) => other.id == group.id);
      if (at < 0) {
        own.add(group);
      } else if (remove) {
        own.removeAt(at);
      } else {
        own[at] = group;
      }
      try {
        await PrefsService.instance.saveMonitorGroups(
          key,
          List.unmodifiable(own),
        );
      } catch (_) {
        throw const MonitorGroupException('Could not save this group.');
      }
    }
    _monitorScopeKey(menu);
  }

  void _checkGroup(
    MonitorGroupMenu menu,
    MonitorGroup group, {
    bool saved = true,
  }) {
    if (!monitorGroupsCurrent(menu) ||
        !group.valid ||
        saved && !monitorGroups(menu).any(group.matches)) {
      throw const MonitorGroupException('Group or mix changed. Reopen groups.');
    }
    if (!menu.complete(group.strips)) {
      throw const MonitorGroupException('Select both linked inputs.');
    }
    for (final key in group.strips) {
      final ch = engine.strips.where((s) => s.key == key).firstOrNull?.ch;
      if (ch == null ||
          !monitorMemberAvailable(menu, key) ||
          menu.fields.values.any((field) => ps.isPending(_maps, ch, field))) {
        throw MonitorGroupException('${menu.label(key)} is unavailable.');
      }
    }
  }

  @override
  Future<MonitorGroupCapture> captureMonitorGroup(
    MonitorGroupMenu menu,
    MonitorGroup group,
  ) async {
    if (!_monitorForeground) {
      throw const MonitorGroupException('Refresh the group.');
    }
    if (_groupRequest != null) throw const MonitorGroupException('Mixer busy.');
    _checkGroup(menu, group);
    _interruptMonitorGroup();
    _groupMenu = menu;
    _groupOwner = _mixScope!;
    final started = _nowMs();
    final result = await _requestMonitor(_groupOwner!, 'capture', group: group);
    _checkGroup(menu, group);
    if (!identical(_groupMenu, menu) || result['status'] != 'captured') {
      throw MonitorGroupException(
        result['message'] is String
            ? plainMessage(result['message'] as String)
            : 'Could not read this group.',
      );
    }
    // Allow for the round trip. The engine independently enforces its own
    // monotonic deadline and checks every member again just before writing.
    final lifetime = result['valid_for_ms'];
    final deadline = lifetime is int && lifetime > 0
        ? started + lifetime
        : null;
    if (deadline != null && deadline <= _nowMs()) {
      throw const MonitorGroupException('Review expired.');
    }
    final expiry = deadline == null ? null : Completer<void>();
    final capture = MonitorGroupCapture.parse(
      menu,
      group,
      result,
      expired: expiry?.future,
    );
    final id = result['capture_id'];
    if (capture.offsets.length > 1) {
      if (id is! String || id.isEmpty || id.length > 128 || deadline == null) {
        throw const MonitorGroupException('The mixer did not confirm the group. Check the mixer.');
      }
      _groupPermit = id;
      _groupDeadline = deadline;
      _groupExpiry = expiry;
    }
    return _groupCapture = capture;
  }

  @override
  Future<void> moveMonitorGroup(
    MonitorGroupCapture capture,
    double offset,
  ) async {
    final menu = capture.menu;
    if (!_monitorForeground ||
        _groupRequest != null ||
        !identical(_groupCapture, capture) ||
        _groupPermit == null ||
        !offset.isFinite ||
        offset == 0 ||
        !capture.offsets.contains(offset)) {
      throw const MonitorGroupException('Refresh this group first.');
    }
    _checkGroup(menu, capture.group);
    if (_groupDeadline == null || _nowMs() >= _groupDeadline!) {
      _interruptMonitorGroup();
      throw const MonitorGroupException('Review expired.');
    }
    _groupCapture = null;
    _movingGroup = capture;
    _groupExpiry = null;
    try {
      final result = await _requestMonitor(
        _mixScope!,
        'move',
        group: capture.group,
        offset: offset,
      );
      if (!identical(_movingGroup, capture) || !_groupAvailable(capture)) {
        throw const MonitorGroupException('Mix changed. Check the levels.');
      }
      capture.verify(offset, result);
    } finally {
      if (identical(_movingGroup, capture)) {
        _movingGroup = null;
        _groupPermit = null;
        _groupDeadline = null;
      }
    }
  }

  String _nextGroupRequest() =>
      'group-${DateTime.now().microsecondsSinceEpoch}-${++_groupSequence}';

  Future<Map<String, dynamic>> _requestMonitor(
    _MixScope scope,
    String operation, {
    MonitorGroup? group,
    double? offset,
  }) {
    if (!_monitorForeground || _groupRequest != null || scope != _mixScope) {
      throw const MonitorGroupException('Mixer busy or disconnected.');
    }
    final id = _nextGroupRequest();
    final payload = jsonEncode({
      'cmd': 'monitor_group',
      'request_id': id,
      'driver': scope.driver,
      'epoch': scope.epoch,
      'operation': operation,
      if (group != null) ...{
        'destination': scope.source,
        'strips': group.strips,
      },
      if (offset != null) ...{'capture_id': _groupPermit, 'offset_db': offset},
    });
    final request = _groupRequest = _MixRequest(
      scope,
      id,
      operation,
      payload,
      _nowMs() + 20000,
    );
    unawaited(
      _command(scope.client, payload).catchError((Object _) {
        if (identical(_groupRequest, request)) _interruptMonitorGroup();
      }),
    );
    return request.done.future;
  }

  bool _groupAvailable(MonitorGroupCapture capture) {
    try {
      _checkGroup(capture.menu, capture.group);
      return true;
    } on MonitorGroupException {
      return false;
    }
  }

  @override
  bool _monitorCommandAllowed(Map command) {
    if (_musicianTargets.allowed(command)) return true;
    final request = _groupRequest;
    if (!_monitorForeground ||
        request == null ||
        request.scope != _mixScope ||
        request.payload != jsonEncode(command)) {
      return false;
    }
    if (request.operation != 'move') return true;
    final capture = _movingGroup;
    return capture != null &&
        _groupPermit != null &&
        command['capture_id'] == _groupPermit &&
        _groupDeadline != null &&
        _nowMs() < _groupDeadline! &&
        _groupAvailable(capture);
  }

  @override
  void _receiveMonitorGroup(Map<String, dynamic> frame) {
    if (_musicianTargets.receive(frame)) return;
    final request = _groupRequest;
    if (request == null ||
        frame['request_id'] != request.id ||
        frame['driver'] != request.scope.driver ||
        frame['epoch'] is! int ||
        frame['epoch'] != request.scope.epoch ||
        frame['operation'] != request.operation) {
      return;
    }
    final result = frame['result'];
    if (_nowMs() >= request.deadline ||
        request.scope != _mixScope ||
        result is! Map<String, dynamic>) {
      _interruptMonitorGroup();
      return;
    }
    _groupRequest = null;
    request.done.complete(result);
  }

  @override
  void _pollMonitorGroup(double now) {
    _musicianTargets.poll(now);
    final request = _groupRequest;
    if (request == null && _groupDeadline != null && now >= _groupDeadline!) {
      final expiry = _groupExpiry;
      _interruptMonitorGroup();
      expiry?.complete();
      return;
    }
    if (request != null &&
        (request.deadline <= now ||
            request.scope != _mixScope ||
            _groupMenu != null && !monitorGroupsCurrent(_groupMenu!))) {
      _interruptMonitorGroup();
    }
  }

  void _revokeGroupPermit() {
    final owner = _groupOwner;
    final id = _groupPermit;
    if (owner == null || id == null) return;
    _groupPermit = null;
    _cancelMonitorCapture(owner, id);
  }

  void _cancelMonitorCapture(_MixScope owner, String id) {
    // Revocation only, even if local access just changed. The original move
    // remains authoritative for the count of independently confirmed writes.
    unawaited(
      _api
          .cmd(
            owner.client,
            jsonEncode({
              'cmd': 'monitor_group',
              'request_id': _nextGroupRequest(),
              'driver': owner.driver,
              'epoch': owner.epoch,
              'operation': 'cancel',
              'capture_id': id,
            }),
          )
          .catchError((Object _) {}),
    );
  }

  @override
  void stopMonitorMove(MonitorGroupMenu menu) {
    if (identical(_groupMenu, menu) && _groupRequest?.operation == 'move') {
      _revokeGroupPermit();
    }
  }

  @override
  void closeMonitorGroups(MonitorGroupMenu menu) {
    if (identical(_groupMenu, menu)) _interruptMonitorGroup();
  }

  @override
  void _suspendMonitorGroup() {
    _musicianTargets.interrupt();
    if (_groupRequest?.operation == 'move') {
      _revokeGroupPermit();
      return;
    }
    final expiry = _groupExpiry;
    _interruptMonitorGroup();
    // Discard a pending drag or fine adjustment. The inactive guard
    // blocks the ordinary idle renewal until the operator is back.
    expiry?.complete();
  }

  @override
  void _interruptMonitorGroup() {
    _musicianTargets.interrupt();
    _revokeGroupPermit();
    _groupDeadline = null;
    _groupExpiry = null;
    _groupOwner = null;
    _groupMenu = null;
    _groupCapture = null;
    _movingGroup = null;
    final request = _groupRequest;
    _groupRequest = null;
    request?.done.complete({'status': 'uncertain'});
  }
}
