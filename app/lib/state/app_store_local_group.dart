part of 'app_store.dart';

abstract interface class _AppStoreLocalGroupContract
    implements LocalGroupStore {
  void _receiveLocalGroup(Map<String, dynamic> frame);

  /// True when the groups that are shown have changed.
  bool _receiveSharedGroups(Map<String, dynamic> frame);
  bool _sharedGroupsAllowed(Map command);
  void _pollLocalGroups();
  void _interruptLocalGroups();
  bool _localGroupCommandAllowed(Map command);
}

typedef _LocalOwner = ({
  _MixScope mix,
  String address,
  String model,
  int? host,
  int revision,
});

class _LocalRequest {
  final _LocalOwner owner;
  final String id, operation, payload;
  final int started;
  final bool processor;
  final String? token;
  final MonitorGroup? group;
  final done = Completer<Map<String, dynamic>>();
  bool stopped = false;
  _LocalRequest(
    this.owner,
    this.id,
    this.operation,
    this.payload,
    this.started,
    this.token,
    this.group,
    this.processor,
  );
  bool get capturing => operation == 'capture' || operation == 'capture_pairs';
  bool get writing =>
      operation == 'move' ||
      operation == 'mute' ||
      operation == 'restore' ||
      processor && operation == 'apply';
  int get until => started + (writing ? 45000 : 12000);
}

/// The groups of one mix that the host keeps for all devices.
class _SharedGroups {
  final String destination, list;
  final int revision;
  final List<MonitorGroup> groups;
  _SharedGroups._(this.destination, this.list, this.revision, this.groups);

  static _SharedGroups? read(Map frame) {
    final groups = MonitorGroup.readList(frame['groups']);
    if (frame case {
      'destination': final String destination,
      'list': final String list,
      'revision': final int revision,
    } when groups != null && frame['error'] == null) {
      return _SharedGroups._(destination, list, revision, groups);
    }
    return null;
  }

  bool has(String id) => groups.any((group) => group.id == id);
}

class _SharedAsk {
  final _LocalOwner owner;
  final String id, payload;
  final int until;

  /// About a mix other than the main one.
  final bool sends;

  /// Null when the host did not answer.
  final done = Completer<Map<String, dynamic>?>();
  _SharedAsk(this.owner, this.id, this.payload, this.until, this.sends);
}

/// One client, one outstanding write, one optional inverse. No value from
/// preferences or the optimistic strip cache travels on the write path.
mixin _AppStoreLocalGroups
    on
        _AppStoreContext,
        _AppStoreMixCopy,
        _AppStoreStrips,
        _AppStoreLayerActions {
  late final _processors = _GroupProcessors(this);
  @override
  ProcessorGroupStore get processorGroups => _processors;

  final _localClock = Stopwatch()..start();
  final _lateGroups = <String, _LocalRequest>{};
  int _localSequence = 0, _localRevision = 0, _localUntil = 0;
  bool _localDisposed = false, _localSaving = false;
  _LocalRequest? _localRequest;
  LocalGroupMenu? _localMenu;
  LocalGroupCapture? _localCapture;
  LocalGroupReceipt? _localReceipt;
  String? _localToken, _localPairToken;
  Completer<void>? _localExpiry;

  /// Null without a host that keeps groups.
  _SharedGroups? _shared;

  /// The revision that the open page shows.
  int? _sharedSeen;
  _SharedAsk? _sharedAsk;

  int? get _localHost => switch (_api) {
    final SessionEngineApi transport => transport.polledSession,
    _ => null,
  };

  _LocalOwner? get _localOwner {
    final mix = _mixScope;
    if (_localDisposed ||
        !_monitorForeground ||
        mix == null ||
        sendsOnFaders ||
        !_hasFaderLaw ||
        engine.linkState != 'connected' ||
        engine.linkIp.isEmpty ||
        engine.model.isEmpty ||
        _transportError.isNotEmpty ||
        mix.client.isEmpty) {
      return null;
    }
    return _ownerOf(mix);
  }

  _LocalOwner _ownerOf(_MixScope mix) => (
    mix: mix,
    address: engine.linkIp,
    model: engine.model,
    host: _localHost,
    revision: _localRevision,
  );

  bool _sameLocalHost(_LocalOwner owner) =>
      owner.mix.client == _clientId &&
      owner.host == _localHost &&
      owner.mix.writer == engine.clientId &&
      owner.mix.driver == engine.driver &&
      owner.address == engine.linkIp &&
      owner.model == engine.model &&
      owner.mix.epoch == engine.syncEpoch;

  @override
  Future<LocalGroupMenu?> inspectLocalGroups() async {
    final owner = _localOwner;
    if (owner == null ||
        _localSaving ||
        _localRequest != null ||
        _localToken != null) {
      return null;
    }
    _localMenu = null;
    _localPairToken = null;
    _shared = null;
    final asked = _api is SessionEngineApi &&
            engine.functions?.contains('shared_groups') == true
        ? _askShared(owner, owner.mix.source)
        : null;
    try {
      var result = await _requestLocal(owner, 'inspect_pairs').done.future;
      // Older relays reject the new read. Fall back only on a correlated
      // refusal and never replay a capture or mutation.
      final legacy = result['status'] == 'refused';
      if (legacy && _localOwner == owner) {
        result = await _requestLocal(owner, 'inspect').done.future;
      }
      // With an error the groups of this device are used, as without a host.
      if (asked != null && await asked == null) return null;
      final profile = result['profile'], targets = result['targets'];
      if (owner != _localOwner ||
          result['status'] != 'available' ||
          profile is! Map ||
          targets is! List ||
          targets.length > engine.strips.length ||
          targets.toSet().length != targets.length) {
        return null;
      }
      final destination = profile['destination'],
          limit = profile['max_members'];
      if (destination is! String ||
          destination.isEmpty ||
          destination != owner.mix.source ||
          limit is! int ||
          limit < 2 ||
          !_mixTargetAllowed(destination)) {
        return null;
      }
      final pairs = MonitorGroup.readPairs(result), token = result['token'];
      if (pairs == null ||
          targets.length + pairs.length * 2 > engine.strips.length ||
          pairs.isNotEmpty &&
              (legacy ||
                  token is! String ||
                  token.isEmpty ||
                  token.length > 128)) {
        return null;
      }
      Strip? visible(String key) {
        final strip = engine.strips.where((s) => s.key == key).singleOrNull;
        return strip != null &&
                isMixerStripVisible(strip) &&
                _mixMemberAvailable(key)
            ? strip
            : null;
      }

      final approved = <String>{}, linked = <(String, String)>[];
      for (final key in targets) {
        if (key is! String || key.isEmpty) return null;
        if (visible(key) != null) approved.add(key);
      }
      for (final (a, b) in pairs) {
        if (targets.contains(a) || targets.contains(b)) return null;
        if (visible(a) == null || visible(b) == null) continue;
        approved.addAll([a, b]);
        linked.add((a, b));
      }
      if (approved.length < 2) return null;
      final names = <String, String>{}, labels = <String, String>{};
      for (final strip in engine.strips) {
        if (!approved.contains(strip.key)) continue;
        names[strip.key] = engine.givenName(strip);
        labels[strip.key] = _mixStripLabel(strip.key);
      }
      if (linked.isNotEmpty) _localPairToken = token as String;
      final mix = engine.strips.where((s) => s.key == destination).firstOrNull;
      return _localMenu = LocalGroupMenu(
        owner: owner,
        destination: destination,
        title: mix == null ? _mixLabel(destination) : engine.stripName(mix),
        maxMembers: limit,
        identities: Map.unmodifiable(labels),
        names: Map.unmodifiable(names),
        pairs: List.unmodifiable(linked),
      );
    } on LocalGroupException {
      return null;
    }
  }

  @override
  bool localGroupsCurrent(LocalGroupMenu menu) =>
      identical(menu, _localMenu) &&
      menu.owner == _localOwner &&
      _mixTargetAllowed(menu.destination);

  bool _eligibleLocal(Strip strip, String? partner) {
    // Linked groups require actual hardware coupling for both fields.
    // A software pair or a shared send is insufficient.
    bool coupled(LayerField field) =>
        partner == null || _inputScope(strip.ch, field.name)?.native == true;
    bool available(LayerField field, {bool readOnly = false}) =>
        _layerInputAvailable(
          strip,
          field,
          partner,
          partner != null,
          readOnly,
        );

    final policy = engine.clientPolicy;
    // A group can be muted without the right to move its faders, and moved
    // without the right to mute.
    final open = policy?.allowsChannels != false
        ? available(LayerField.mute) &&
              available(LayerField.fader, readOnly: true)
        : available(LayerField.fader) && engine.valueKnown(strip.ch, 'mute');
    if (!isMixerStripVisible(strip) ||
        !open ||
        !coupled(LayerField.mute) ||
        !coupled(LayerField.fader) ||
        _presetEditingBlocked(strip.ch, 'link') ||
        policy?.allowsUnmuteAt(strip.fader) == false) {
      return false;
    }
    if (partner != null) return true;
    final pair = engine.stereoPairs
        .where((p) => p.contains(strip.ch))
        .firstOrNull;
    return pair == null ||
        pair.every(
          (ch) =>
              engine.valueCurrent(ch, 'link') &&
              engine.params[ch]?['link'] == false &&
              !ps.isPending(_maps, ch, 'link'),
        );
  }

  @override
  bool localMemberAvailable(LocalGroupMenu menu, String key) {
    if (!localGroupsCurrent(menu) || !menu.identities.containsKey(key)) {
      return false;
    }
    final unit = menu.unit(key);
    for (final member in unit) {
      final strip = engine.strips.where((s) => s.key == member).singleOrNull;
      final partner = unit.where((k) => k != member).singleOrNull;
      if (strip == null || !_eligibleLocal(strip, partner)) return false;
    }
    return true;
  }

  String _localGroupKey(LocalGroupMenu menu) {
    if (!localGroupsCurrent(menu)) {
      throw const LocalGroupException('Reopen groups');
    }
    final owner = menu.owner as _LocalOwner;
    // Reuse the identity-only monitor library with its own namespace.
    return MixerScopes.groupKey([
      'input-groups',
      owner.mix.driver,
      owner.model,
      mixerScope,
      menu.destination,
    ]);
  }

  @override
  List<MonitorGroup> localGroups(LocalGroupMenu menu) {
    final groups = _groupsOf(menu);
    _sharedSeen = _shared?.revision;
    return groups;
  }

  /// Those of the host, then those that are only on this device.
  List<MonitorGroup> _groupsOf(LocalGroupMenu menu) {
    final own = _ownGroups(menu), shared = _shared;
    if (shared == null) return own;
    return List.unmodifiable([
      ...shared.groups,
      for (final group in _unshared(_localGroupKey(menu), own, shared))
        if (!shared.has(group.id)) group,
    ]);
  }

  /// A group stays saved on this device after it was shared, for when there is
  /// no host. It is not shown twice.
  Iterable<MonitorGroup> _unshared(
    String key,
    List<MonitorGroup> own,
    _SharedGroups shared,
  ) {
    final decided = PrefsService.instance.groupsDecided(key);
    final given = shared.list.isEmpty ? null : decided[shared.list];
    return own.where(
      (group) =>
          given?.contains(group.id) != true &&
          !shared.groups.any(group.sameContent),
    );
  }

  @override
  bool isUnsharedGroup(LocalGroupMenu menu, MonitorGroup group) =>
      localGroupsCurrent(menu) && _shared?.has(group.id) == false;

  bool get _mayChangeShared =>
      engine.canLeadSelection && blockedAccess.isEmpty;

  @override
  bool get mayShareGroups => _shared != null && _mayChangeShared;

  @override
  bool canEditLocalGroup(LocalGroupMenu menu, MonitorGroup group) =>
      mayShareGroups || _shared?.has(group.id) != true;

  @override
  List<MonitorGroup> groupsToShare(LocalGroupMenu menu) {
    final shared = _shared;
    if (shared == null || !mayShareGroups) return const [];
    final key = _localGroupKey(menu);
    final kept = PrefsService.instance.groupsDecided(key)[''];
    return [
      for (final group in _unshared(key, _ownGroups(menu), shared))
        if (kept?.contains(group.id) != true) group,
    ];
  }

  @override
  Future<void> shareGroups(
    LocalGroupMenu menu,
    List<MonitorGroup> groups, {
    required bool share,
  }) async {
    final key = _localGroupKey(menu), own = _ownGroups(menu);
    if (groups.isEmpty) return;
    if (_shared == null || !groups.every((group) => own.any(group.matches))) {
      throw _groupsChanged;
    }
    if (!mayShareGroups) {
      throw const LocalGroupException('You may not change shared groups');
    }
    // One that somebody else took away since it was shown does not come back.
    if (share && _sharedSeen != null && _shared?.revision != _sharedSeen) {
      throw _groupsChanged;
    }
    if (_localSaving || _localRequest != null || _localReceipt != null) {
      throw const LocalGroupException('Finish the current group');
    }
    _clearLocal(release: true);
    _localSaving = true;
    try {
      var list = '';
      if (share) {
        final next = [...?_shared?.groups];
        final ids = {for (final group in next) group.id};
        final names = {for (final group in next) group.name.trim().toLowerCase()};
        for (final group in groups) {
          next.add(
            MonitorGroup(
              id: ids.add(group.id) ? group.id : _nextLocalRequest(),
              name: _freeName(group.name.trim(), names),
              strips: group.strips,
              pairs: group.pairs,
            ),
          );
        }
        list = await _saveShared(menu, next);
      }
      await _saveDecided(key, list, groups);
    } finally {
      _localSaving = false;
    }
  }

  /// Notes that [groups] of this device are in [list] of a host, or stay on
  /// this device when it has no name.
  Future<void> _saveDecided(
    String key,
    String list,
    List<MonitorGroup> groups,
  ) async {
    final decided = PrefsService.instance.groupsDecided(key);
    (decided[list] ??= {}).addAll([for (final group in groups) group.id]);
    try {
      await PrefsService.instance.saveGroupsDecided(key, decided);
    } catch (_) {
      throw const LocalGroupException('Could not save groups');
    }
  }

  /// [name], with a number when it is among [taken] already.
  static String _freeName(String name, Set<String> taken) {
    var free = name;
    for (var number = 2; !taken.add(free.toLowerCase()); number++) {
      final end = ' $number', start = name.runes.toList();
      while (String.fromCharCodes(start).length + end.length > 48) {
        start.removeLast();
      }
      free = '${String.fromCharCodes(start)}$end';
    }
    return free;
  }

  /// Brings the groups of the host to [groups], and returns which list it is.
  Future<String> _saveShared(
    LocalGroupMenu menu,
    List<MonitorGroup> groups,
  ) async {
    final owner = menu.owner as _LocalOwner, mix = owner.mix.source;
    final known = _shared;
    if (known == null) throw _groupsChanged;
    if (!_sharesEachMix) {
      return (await _writeShared(owner, mix, known, {'groups': groups})).list;
    }
    final changes = <Map<String, Object>>[
      for (final old in known.groups)
        if (!groups.any((group) => group.id == old.id)) {'remove': old.id},
      for (final group in groups)
        if (!known.groups.any(group.matches)) {'save': group},
    ];
    var shared = known;
    for (final change in changes) {
      shared = await _writeShared(owner, mix, shared, {'change': change});
    }
    return shared.list;
  }

  /// Whether the host keeps the groups of every mix and changes them one at a
  /// time. An older one has only those of the main mix.
  bool get _sharesEachMix =>
      _api is SessionEngineApi &&
      engine.functions?.contains('shared_mix_groups') == true;

  /// Changes the groups that the host had in [shared], and returns the new ones.
  Future<_SharedGroups> _writeShared(
    _LocalOwner owner,
    String destination,
    _SharedGroups shared,
    Map<String, Object> change, {
    bool sends = false,
  }) async {
    final answer = await _askShared(
      owner,
      destination,
      sends: sends,
      write: {'expected_revision': shared.revision, ...change},
    );
    if (answer == null) {
      throw const LocalGroupException('No answer. Reopen groups');
    }
    if (answer['error'] case final String message) {
      throw LocalGroupException(message);
    }
    final saved = _SharedGroups.read(answer);
    if (saved == null) throw const LocalGroupException('Reopen groups');
    return saved;
  }

  /// Reads the groups of the host for a mix, or changes them with [write].
  Future<Map<String, dynamic>?> _askShared(
    _LocalOwner owner,
    String destination, {
    bool sends = false,
    Map<String, Object>? write,
  }) {
    _endShared(_sharedAsk, null);
    final id = _nextLocalRequest();
    final payload = jsonEncode({
      'cmd': 'shared_groups',
      'request_id': id,
      'driver': owner.mix.driver,
      'epoch': owner.mix.epoch,
      'destination': destination,
      ...?write,
    });
    final ask = _sharedAsk = _SharedAsk(
      owner,
      id,
      payload,
      _localClock.elapsedMilliseconds + 8000,
      sends,
    );
    unawaited(
      _command(
        owner.mix.client,
        payload,
      ).catchError((Object _) => _endShared(ask, null)),
    );
    return ask.done.future;
  }

  void _endShared(_SharedAsk? ask, Map<String, dynamic>? answer) {
    if (ask == null || !identical(ask, _sharedAsk)) return;
    _sharedAsk = null;
    ask.done.complete(answer);
  }

  @override
  bool _sharedGroupsAllowed(Map command) =>
      _sharedAsk?.payload == jsonEncode(command) &&
      (!command.containsKey('expected_revision') || _mayChangeShared);

  @override
  bool _receiveSharedGroups(Map<String, dynamic> frame) {
    if (frame['driver'] != engine.driver ||
        frame['epoch'] != engine.syncEpoch) {
      return false;
    }
    final ask = _sharedAsk, known = _shared;
    final answers = ask != null && ask.id == frame['request_id'];
    if (ask != null && answers && ask.sends) {
      final changed = _noteMixGroups(_SharedGroups.read(frame), ask);
      _endShared(ask, frame);
      return changed;
    }
    final next = _SharedGroups.read(frame);
    // A later change may arrive before the answer has been used.
    final newer = next != null &&
        (known == null
            ? answers
            : known.destination == next.destination &&
                  known.revision < next.revision);
    if (newer) _shared = next;
    if (answers) _endShared(ask, frame);
    return newer && known != null || _noteMixGroups(next, null);
  }

  /// The groups of the mix that was opened last, other than the main one, and
  /// for whom they were read. They stay for a group that is on the faders.
  _SharedGroups? _mixShared;
  _MixScope? _mixSharedFor;

  /// True when they have changed since they were read. [ask] is the question
  /// that [next] answers.
  bool _noteMixGroups(_SharedGroups? next, _SharedAsk? ask) {
    final known = _mixShared;
    if (ask != null &&
        (known == null ||
            ask.owner.mix != _mixSharedFor ||
            next != null && next.destination != known.destination)) {
      _mixShared = next;
      _mixSharedFor = ask.owner.mix;
      return false;
    }
    if (next == null ||
        known == null ||
        next.destination != known.destination ||
        next.revision <= known.revision) {
      return false;
    }
    _mixShared = next;
    return true;
  }

  List<MonitorGroup> _ownGroups(LocalGroupMenu menu) {
    try {
      return PrefsService.instance.monitorGroups(_localGroupKey(menu));
    } on MonitorGroupException catch (e) {
      throw LocalGroupException(e.message);
    }
  }

  static const _groupsChanged = LocalGroupException(
    'Groups changed. Reopen groups',
  );

  bool _validLocalGroup(LocalGroupMenu menu, MonitorGroup group) =>
      group.valid &&
      group.strips.length >= 2 &&
      group.strips.length <= menu.maxMembers &&
      (group.pairs.isEmpty || _localPairToken != null) &&
      menu.compatible(group) &&
      menu
          .unitKeys(group.strips)
          .every((key) => localMemberAvailable(menu, key));

  @override
  Future<void> saveLocalGroups(
    LocalGroupMenu menu,
    List<MonitorGroup> groups,
  ) async {
    if (_localSaving || _localRequest != null || _localReceipt != null) {
      throw const LocalGroupException('Finish the current group');
    }
    final key = _localGroupKey(menu), saved = _groupsOf(menu);
    final own = _ownGroups(menu), shared = _shared;
    if (shared?.revision != _sharedSeen) throw _groupsChanged;
    final ids = <String>{};
    for (final group in groups) {
      final name = group.name.trim().toLowerCase();
      final changed = !saved.any(group.matches);
      // One of this device can have the name of a shared one.
      if (!ids.add(group.id) ||
          changed &&
              groups.any(
                (other) =>
                    other.id != group.id &&
                    other.name.trim().toLowerCase() == name,
              )) {
        throw const LocalGroupException('Choose a unique group name');
      }
      if (changed && !_validLocalGroup(menu, group)) {
        throw const LocalGroupException('Check the selected inputs');
      }
    }
    bool isShared(MonitorGroup group) =>
        shared != null &&
        (shared.has(group.id) ||
            mayShareGroups && !saved.any((old) => old.id == group.id));
    bool same(List<MonitorGroup> a, List<MonitorGroup> b) =>
        a.length == b.length &&
        a.indexed.every((row) => row.$2.matches(b[row.$1]));
    final nextShared = groups.where(isShared).toList();
    final nextOwn = [
      for (final group in groups)
        if (!isShared(group)) group,
      // What is not shown here is not lost.
      for (final group in own)
        if (shared?.has(group.id) == true ||
            !saved.any((old) => old.id == group.id))
          group,
    ];
    final share = shared != null && !same(nextShared, shared.groups);
    if (share && !mayShareGroups) {
      throw const LocalGroupException('You may not change shared groups');
    }
    _clearLocal(release: true);
    _localSaving = true;
    try {
      if (share) await _saveShared(menu, nextShared);
      if (!same(nextOwn, own)) {
        await PrefsService.instance.saveMonitorGroups(
          key,
          List.unmodifiable(nextOwn),
        );
      }
    } on LocalGroupException {
      rethrow;
    } catch (_) {
      throw const LocalGroupException('Could not save groups');
    } finally {
      _localSaving = false;
    }
    if (!localGroupsCurrent(menu)) {
      throw const LocalGroupException('Mix changed. Reopen groups');
    }
  }

  // The provider confirms every write. Cached values can only veto a review,
  // never act as its readback. A pending strip edit always takes priority.
  bool _localMatches(List<LocalGroupMember> rows) {
    for (final row in rows) {
      final strip = engine.strips.where((s) => s.key == row.key).singleOrNull;
      if (strip == null ||
          !_layerIdentityMatches(strip, row.name, row.source) ||
          !strip.fader.isFinite ||
          strip.muted != row.muted ||
          (strip.fader - row.fader.value).abs() >
              math.max(strip.fader.abs(), row.fader.value.abs()) * 1.2e-7) {
        return false;
      }
    }
    return true;
  }

  bool _currentLocal(LocalGroupCapture capture) =>
      _localToken != null &&
      _localClock.elapsedMilliseconds < _localUntil &&
      _validLocalGroup(capture.menu, capture.group);

  @override
  bool localCaptureCurrent(LocalGroupCapture capture) =>
      identical(capture, _localCapture) &&
      _currentLocal(capture) &&
      _localMatches(capture.members);

  @override
  bool localReceiptCurrent(LocalGroupReceipt receipt) =>
      identical(receipt, _localReceipt) && _currentLocal(receipt.capture);

  @override
  Future<LocalGroupCapture> captureLocalGroup(
    LocalGroupMenu menu,
    MonitorGroup group,
  ) async {
    if (!menu.compatible(group)) {
      throw const LocalGroupException('Links changed. Edit the group');
    }
    if (_localSaving ||
        _localRequest != null ||
        _localReceipt != null ||
        !_validLocalGroup(menu, group)) {
      throw const LocalGroupException('Check the selected inputs');
    }
    if (!_groupsOf(menu).any(group.matches)) throw _groupsChanged;
    _clearLocal(release: true);
    final owner = menu.owner as _LocalOwner;
    final paired = group.pairs.isNotEmpty;
    final req = _requestLocal(
      owner,
      paired ? 'capture_pairs' : 'capture',
      token: paired ? _localPairToken : null,
      group: group,
    );
    final result = await req.done.future;
    if (result['status'] != 'captured') {
      throw LocalGroupException.fromResult(result, writing: false);
    }
    try {
      final expiry = Completer<void>();
      final capture = LocalGroupCapture.parse(
        menu,
        group,
        result,
        expiry.future,
      );
      if (!_validLocalGroup(menu, group) ||
          !_localMatches(capture.members) ||
          !_groupsOf(menu).any(group.matches) ||
          capture.moves.any(
            (m) => m.levels.any(
              (v) => engine.clientPolicy?.allowsFader(v.value) == false,
            ),
          )) {
        throw const LocalGroupException('Inputs changed. Read again');
      }
      _retainLocal(req, result, expiry);
      return _localCapture = capture;
    } on LocalGroupException {
      _releaseResult(req, result);
      rethrow;
    }
  }

  @override
  Future<LocalGroupReceipt> moveLocalGroup(
    LocalGroupCapture capture,
    int choice,
  ) {
    if (choice < 0 || choice >= capture.moves.length) {
      throw const LocalGroupException('Choose a level');
    }
    return _applyLocal(capture, choice);
  }

  @override
  Future<LocalGroupReceipt> muteLocalGroup(LocalGroupCapture capture) {
    if (!capture.canMute) throw const LocalGroupException('Mute unavailable');
    return _applyLocal(capture, null);
  }

  Future<LocalGroupReceipt> _applyLocal(
    LocalGroupCapture capture,
    int? choice,
  ) async {
    if (_localRequest != null ||
        !localCaptureCurrent(capture) ||
        !_groupsOf(capture.menu).any(capture.group.matches)) {
      throw const LocalGroupException('Review expired');
    }
    final req = _requestLocal(
      capture.menu.owner as _LocalOwner,
      choice == null ? 'mute' : 'move',
      choice: choice,
      token: _localToken,
    );
    final result = await req.done.future.whenComplete(() => _clearLocal());
    if (result['status'] != 'verified') {
      _stopLocal(req);
      throw LocalGroupException.fromResult(result, writing: true);
    }
    final expiry = Completer<void>();
    try {
      final receipt = LocalGroupReceipt.parse(
        capture,
        choice,
        result,
        expiry.future,
      );
      if (localGroupsCurrent(capture.menu)) {
        _retainLocal(req, result, expiry);
        _localReceipt = receipt;
      } else {
        _releaseResult(req, result);
        expiry.complete();
      }
      return receipt;
    } on LocalGroupException {
      _releaseResult(req, result);
      rethrow;
    }
  }

  @override
  Future<void> restoreLocalGroup(LocalGroupReceipt receipt) async {
    final capture = receipt.capture;
    if (_localRequest != null ||
        !localReceiptCurrent(receipt) ||
        !_localMatches(receipt.members) ||
        !_groupsOf(capture.menu).any(capture.group.matches)) {
      throw const LocalGroupException('Inputs changed. Check the mix');
    }
    final req = _requestLocal(
      capture.menu.owner as _LocalOwner,
      'restore',
      token: _localToken,
    );
    final result = await req.done.future.whenComplete(() => _clearLocal());
    if (result['status'] != 'restored') {
      _stopLocal(req);
      throw LocalGroupException.fromResult(result, writing: true);
    }
    receipt.verifyRestore(result);
  }

  @override
  Future<void> keepLocalGroup(LocalGroupReceipt receipt) async {
    if (_localRequest != null ||
        !identical(_localReceipt, receipt) ||
        !localGroupsCurrent(receipt.capture.menu)) {
      throw const LocalGroupException('Review expired');
    }
    final req = _requestLocal(
      receipt.capture.menu.owner as _LocalOwner,
      'keep',
      token: _localToken,
    );
    final result = await req.done.future.whenComplete(() => _clearLocal());
    if (result['status'] != 'kept') {
      throw LocalGroupException.fromResult(result, writing: false);
    }
  }

  String _nextLocalRequest() {
    final stamp = DateTime.now().microsecondsSinceEpoch, seq = ++_localSequence;
    return 'input-group-$stamp-$seq';
  }

  _LocalRequest _requestLocal(
    _LocalOwner owner,
    String operation, {
    MonitorGroup? group,
    String? token,
    int? choice,
    bool processor = false,
    String? field,
    List<String>? keys,
    double? delta,
  }) {
    if (_localRequest != null || owner != _localOwner || _localSaving) {
      throw const LocalGroupException('Mixer busy or disconnected');
    }
    final id = _nextLocalRequest();
    final payload = jsonEncode({
      'cmd': processor ? 'processor_group' : 'local_group',
      'operation': operation,
      if (processor) ...{
        'field': ?field,
        'strips': ?keys,
        'delta_db': ?delta,
      },
      'request_id': id,
      'driver': owner.mix.driver,
      'epoch': owner.mix.epoch,
      if (group != null) ...{
        'destination': owner.mix.source,
        'strips': group.strips,
      },
      'token': ?token,
      'choice': ?choice,
    });
    final req = _LocalRequest(
      owner,
      id,
      operation,
      payload,
      _localClock.elapsedMilliseconds,
      token,
      group,
      processor,
    );
    _localRequest = req;
    unawaited(
      _command(owner.mix.client, payload).catchError((Object _) {
        if (identical(_localRequest, req)) _failLocal(req);
      }),
    );
    return req;
  }

  @override
  bool _localGroupCommandAllowed(Map command) {
    final req = _localRequest,
        menu = _localMenu,
        capture = _localCapture,
        receipt = _localReceipt;
    if (req == null ||
        req.owner != _localOwner ||
        req.payload != jsonEncode(command) ||
        _localClock.elapsedMilliseconds >= req.until ||
        req.stopped) {
      return false;
    }
    if (req.processor) return _processors.allowed(req, command);
    if (req.operation == 'inspect' || req.operation == 'inspect_pairs') {
      return true;
    }
    if (menu == null || !localGroupsCurrent(menu)) return false;
    if (req.capturing) {
      final group = req.group;
      final paired = req.operation == 'capture_pairs';
      return group != null &&
          paired == group.pairs.isNotEmpty &&
          req.token == (paired ? _localPairToken : null) &&
          _validLocalGroup(menu, group) &&
          _groupsOf(menu).any(group.matches);
    }
    if (_localToken == null || req.token != _localToken) return false;
    if (req.operation == 'keep') return receipt != null;
    if (req.operation == 'restore') {
      return receipt != null &&
          localReceiptCurrent(receipt) &&
          _localMatches(receipt.members) &&
          _groupsOf(menu).any(receipt.capture.group.matches);
    }
    if (capture == null ||
        !localCaptureCurrent(capture) ||
        !_groupsOf(menu).any(capture.group.matches)) {
      return false;
    }
    if (req.operation == 'mute') return capture.canMute;
    final index = command['choice'];
    return req.operation == 'move' &&
        index is int &&
        index >= 0 &&
        index < capture.moves.length &&
        capture.moves[index].levels.every(
          (v) => engine.clientPolicy?.allowsFader(v.value) != false,
        );
  }

  void _retainLocal(_LocalRequest req, Map result, Completer<void> expiry) {
    final token = result['token'], lifetime = result['valid_for_ms'];
    if (token is! String ||
        token.isEmpty ||
        token.length > 128 ||
        token == req.token ||
        lifetime is! int ||
        lifetime <= 0 ||
        lifetime > 60000 ||
        req.started + lifetime <= _localClock.elapsedMilliseconds ||
        req.owner != _localOwner) {
      throw const LocalGroupException('Review expired. Check the mix');
    }
    _localUntil = req.started + lifetime;
    _localToken = token;
    _localExpiry = expiry;
  }

  // Stop and release consume an opaque permit. They never select a mixer,
  // send control values, or run on a replacement relay.
  void _releaseLocal(
    _LocalOwner owner,
    String operation,
    String token, {
    bool processor = false,
  }) {
    if (!_sameLocalHost(owner)) return;
    unawaited(
      _api
          .cmd(
            owner.mix.client,
            jsonEncode({
              'cmd': processor ? 'processor_group' : 'local_group',
              'request_id': _nextLocalRequest(),
              'operation': operation,
              'driver': owner.mix.driver,
              'epoch': owner.mix.epoch,
              'token': token,
            }),
          )
          .catchError((Object _) {}),
    );
  }

  void _releaseResult(_LocalRequest req, Map result) {
    final token = result['token'];
    if (token is! String || token.isEmpty || token.length > 128) return;
    if (req.capturing && result['status'] == 'captured') {
      _releaseLocal(req.owner, 'cancel', token, processor: req.processor);
    } else if (!req.processor &&
        req.writing &&
        result['status'] == 'verified' &&
        token != req.token) {
      _releaseLocal(req.owner, 'keep', token);
    }
  }

  void _stopLocal(_LocalRequest req) {
    if (req.stopped || !req.writing || req.token == null) return;
    req.stopped = true;
    _releaseLocal(req.owner, 'cancel', req.token!, processor: req.processor);
  }

  void _clearLocal({bool release = false, bool expired = false}) {
    final menu = _localMenu, token = _localToken, expiry = _localExpiry;
    if (release && menu != null && token != null) {
      _releaseLocal(
        menu.owner as _LocalOwner,
        _localReceipt == null ? 'cancel' : 'keep',
        token,
        processor: _processors.review != null,
      );
    }
    _processors.review = null;
    _localUntil = 0;
    _localToken = null;
    _localExpiry = null;
    _localCapture = null;
    _localReceipt = null;
    if (expired) expiry?.complete();
  }

  void _failLocal(_LocalRequest req) {
    if (!identical(req, _localRequest)) return;
    _stopLocal(req);
    if (!_localDisposed && (req.capturing || req.writing)) {
      _lateGroups[req.id] = req;
    }
    _localRequest = null;
    req.done.completeError(
      LocalGroupException(
        req.writing ? 'Check the affected inputs' : 'Mixer unavailable',
      ),
    );
  }

  @override
  void _receiveLocalGroup(Map<String, dynamic> frame) {
    final id = frame['request_id'];
    final req = _lateGroups[id] ?? _localRequest;
    if (req == null ||
        req.id != id ||
        frame['type'] !=
            (req.processor ? 'processor_group_result' : 'local_group_result') ||
        req.operation != frame['operation'] ||
        req.owner.mix.driver != frame['driver'] ||
        frame['epoch'] is! int ||
        req.owner.mix.epoch != frame['epoch']) {
      return;
    }
    final result = frame['result'];
    if (_lateGroups.remove(id) != null) {
      if (result is Map) _releaseResult(req, result);
      return;
    }
    if (result is! Map<String, dynamic> ||
        !_sameLocalHost(req.owner) ||
        _localClock.elapsedMilliseconds >= req.until) {
      _failLocal(req);
      if (result is Map) _releaseResult(req, result);
      return;
    }
    _localRequest = null;
    req.done.complete(result);
  }

  @override
  void _pollLocalGroups() {
    final now = _localClock.elapsedMilliseconds;
    if (_sharedAsk case final ask?
        when now >= ask.until || !_sameLocalHost(ask.owner)) {
      _endShared(ask, null);
    }
    _lateGroups.removeWhere(
      (_, req) => now > req.until + 60000 || !_sameLocalHost(req.owner),
    );
    final req = _localRequest;
    if (req != null) {
      if (now >= req.until || !_sameLocalHost(req.owner)) {
        _failLocal(req);
      } else if (req.owner != _localOwner ||
          req.processor && req.writing && !_processors.scopeCurrent) {
        if (req.writing) {
          _stopLocal(req);
        } else {
          _failLocal(req);
        }
      }
      return;
    }
    final capture = _localCapture, receipt = _localReceipt;
    final review = _processors.review;
    if (review != null && !_processors.current(review) ||
        capture != null && !localCaptureCurrent(capture) ||
        receipt != null && !localReceiptCurrent(receipt)) {
      _clearLocal(release: true, expired: true);
    }
  }

  @override
  void stopLocalGroup(LocalGroupMenu menu) {
    final req = _localRequest;
    if (identical(menu, _localMenu) && req != null) _stopLocal(req);
  }

  @override
  void closeLocalGroups(LocalGroupMenu menu) {
    if (identical(menu, _localMenu)) _interruptLocalGroups();
  }

  @override
  void _interruptLocalGroups({bool dispose = false}) {
    _localRevision++;
    _endShared(_sharedAsk, null);
    _shared = null;
    _sharedSeen = null;
    final req = _localRequest;
    if (dispose) {
      _localDisposed = true;
      _lateGroups.clear();
    }
    if (req != null) {
      // An in-flight mutation still needs its own terminal readback, even
      // if local access changed or the screen was closed.
      if (!dispose && req.writing && _sameLocalHost(req.owner)) {
        _stopLocal(req);
      } else {
        _failLocal(req);
      }
    }
    _clearLocal(release: req == null, expired: true);
    _processors.options = null;
    _localMenu = null;
    _localPairToken = null;
  }
}
