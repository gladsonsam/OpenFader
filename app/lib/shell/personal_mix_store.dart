import '../screens/personal_mix.dart';
import '../state/app_store.dart';

/// A local, session-bound projection. No permissions are granted by selecting
/// a role. The regular device limits and command checks remain in force.
class ShellPersonalMixStore implements PersonalMixStore {
  ShellPersonalMixStore(this._app);

  final AppStore _app;
  MonitorChoice? _choice;
  String? _previousDestination;
  int? _previousSession;

  bool get active => _choice != null;

  @override
  List<MonitorChoice> get choices => [
    for (final row in _app.busRows)
      if (_app.personalMixAuthority(row.id) case final authority?)
        (id: row.id, name: row.name, authority: authority),
  ];

  @override
  String? get unavailableReason {
    if (!_app.engine.connected || _app.transportError.isNotEmpty) {
      return 'Connect to a mixer to choose a monitor mix.';
    }
    if (!_app.engine.capsReady) return 'Waiting for mixer controls.';
    if (choices.isEmpty) {
      return 'No monitor sends are available with the current mixer and access limits.';
    }
    return null;
  }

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
    return true;
  }

  void leave() {
    _choice = null;
    final previous = _previousDestination;
    _previousDestination = null;
    if (previous != null && _previousSession == _app.connectionEpoch) {
      _app.selectBus(previous);
    }
    _previousSession = null;
  }

  bool _current(MonitorChoice choice) =>
      _app.mixerFaderDestination == choice.id &&
      _app.personalMixAuthority(choice.id) == choice.authority;

  @override
  String get name => valid ? _app.masterName : _choice?.name ?? '';

  @override
  bool get valid => _choice != null && _current(_choice!);

  @override
  String get error => _app.visibleError;
}
