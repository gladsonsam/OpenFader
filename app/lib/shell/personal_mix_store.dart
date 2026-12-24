import '../screens/personal_mix.dart';
import '../state/app_store.dart';

/// A local projection. No permissions are granted by selecting a role. The
/// regular device limits and command checks remain in force. The mix belongs
/// to one connection. [follow] takes it along to the next one to the same mixer.
class ShellPersonalMixStore implements PersonalMixStore {
  ShellPersonalMixStore(this._app);

  final AppStore _app;
  MonitorChoice? _choice;
  String? _previousDestination;
  int? _previousSession;

  /// What the chosen mix was on which mixer, while it was last valid.
  PersonalMixRoute? _route;
  (String, String, String)? _mixer;

  /// Runs while a connected mixer has not shown yet whether it has the mix.
  final _asked = Stopwatch();
  static const _patience = Duration(seconds: 6);

  bool get active => _choice != null;
  String get id => _choice?.id ?? '';

  @override
  bool get prepared => _app.engine.prepared;

  @override
  List<MonitorChoice> get choices {
    final list = <MonitorChoice>[];
    final seen = <String>{};
    for (final row in _app.busRows) {
      final authority = _app.personalMixAuthority(row.id);
      if (authority == null) continue;
      // To someone with a mix of their own both sides of it are one.
      if (assigned) {
        final sides = _app.mixMembers(_app.personalMixRoute(row.id)!.target);
        if (sides.isNotEmpty && seen.containsAll(sides)) continue;
        seen.addAll(sides);
      }
      list.add((id: row.id, name: row.name, authority: authority));
    }
    return list;
  }

  /// Whether the host has not said yet what this device may do.
  bool get rightsUnknown => _app.engine.clientPolicy?.waiting == true;

  /// Whether the host gave this device a mix instead of the whole mixer.
  bool get assigned =>
      _app.engine.clientPolicy?.role == 'musician' &&
      _app.engine.clientPolicy?.allowedStrips?.isNotEmpty == true;

  /// Whether [choices] has every mix the host gave. One that never answers
  /// does not hold the others.
  bool get allRead => _allRead;
  bool _allRead = false;
  final _reading = Stopwatch();

  @override
  bool get halfMix => _half;
  bool _half = false;

  /// Looks at what is read by now. True when [allRead] or [halfMix] changed.
  bool look() {
    final engine = _app.engine;
    final before = (_allRead, _half);
    _half = assigned && engine.capsReady && _app.halfMix(_route?.target);
    if (!assigned || !engine.capsReady) {
      _allRead = false;
      _reading
        ..stop()
        ..reset();
    } else {
      _reading.start();
      _allRead =
          engine.loadProgress?.finished == true ||
          _app.ownMixesRead ||
          _half ||
          _reading.elapsed >= _patience;
    }
    return (_allRead, _half) != before;
  }

  @override
  String? get unavailableReason {
    if (!_app.engine.connected || _app.transportError.isNotEmpty) {
      return 'Connect a mixer first';
    }
    if (!_app.engine.capsReady || choices.isEmpty) return 'Loading the mixes';
    return null;
  }

  @override
  bool get none =>
      _app.engine.connected &&
      _app.engine.capsReady &&
      _app.engine.loadProgress?.finished != false &&
      choices.isEmpty;

  bool enter(MonitorChoice choice) {
    if (active || !choices.contains(choice)) return false;
    _previousDestination = _app.mixerFaderDestination;
    _previousSession = _app.connectionEpoch;
    _app.selectBus(choice.id);
    if (!_current(choice)) {
      leave();
      return false;
    }
    _choice = choice;
    _mixer = null;
    follow();
    return true;
  }

  (String, String, String)? get _connected {
    final engine = _app.engine;
    return engine.connected && _app.mixerIdentified
        ? (engine.linkIp, engine.driver, engine.model)
        : null;
  }

  /// The mix was lost with the connection, and the mixer that answers can
  /// still turn out to have it.
  @override
  bool get waiting {
    final choice = _choice, mixer = _mixer, before = _route;
    if (choice == null || mixer == null || before == null || valid || _half) {
      return false;
    }
    final connected = _connected;
    if (connected == null) return _app.engine.connected && !_overdue;
    if (connected != mixer) return false;
    final now = _app.personalMixRoute(choice.id);
    // An output pair that is not read yet looks like no pair at all.
    if (now != null && (now.link == null) == (before.link == null)) {
      return now == before && !_sameConnection(choice);
    }
    final load = _app.engine.loadProgress;
    return load == null ? !_overdue : !load.finished;
  }

  bool get _overdue => _asked.elapsed >= _patience;

  /// Goes on with the same mix once a new connection to the same mixer shows
  /// the same route and this device may still use it.
  void follow() {
    final choice = _choice;
    if (choice == null) return;
    if (valid) {
      _asked
        ..stop()
        ..reset();
      _route = _app.personalMixRoute(choice.id);
      _mixer = _connected ?? _mixer;
      return;
    }
    if (!_app.engine.connected) {
      _asked
        ..stop()
        ..reset();
      return;
    }
    _asked.start();
    if (_mixer == null || _connected != _mixer || _sameConnection(choice)) {
      return;
    }
    final now = _app.personalMixRoute(choice.id);
    final authority = _app.personalMixAuthority(choice.id);
    if (now == null || now != _route || authority == null) return;
    _choice = (id: choice.id, name: choice.name, authority: authority);
    _previousSession = _app.connectionEpoch;
    _app.selectBus(choice.id);
  }

  void leave() {
    _choice = null;
    _route = null;
    _mixer = null;
    final previous = _previousDestination;
    _previousDestination = null;
    if (previous != null) {
      // After a new connection the mix from before can be another one.
      final same = _previousSession == _app.connectionEpoch;
      _app.selectBus(same ? previous : 'main');
    }
    _previousSession = null;
  }

  bool _sameConnection(MonitorChoice choice) =>
      _app.personalMixAuthority(choice.id) == choice.authority;

  bool _current(MonitorChoice choice) =>
      _app.mixerFaderDestination == choice.id && _sameConnection(choice);

  @override
  String get name => valid ? _app.masterName : _choice?.name ?? '';

  @override
  bool get valid => _choice != null && _current(_choice!);
}
