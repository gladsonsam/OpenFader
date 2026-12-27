import 'dart:async';

import 'package:flutter/foundation.dart';

import '../boot/desktop_host.dart';
import '../boot/host_transport.dart' show HostRequestException;
import '../core/join_host.dart';
import '../core/join_link.dart';
import '../core/plain_error.dart';
import '../core/remote_access.dart';
import '../core/steady_clock.dart';

/// A device that looks on until the owner decides what it may do.
typedef WaitingDevice = ({String id, String? name, bool connected});

/// Asks the server of this computer. The shell loop drives it.
class ShellJoinHostStore extends ChangeNotifier implements JoinHostStore {
  ShellJoinHostStore(
    this._host,
    this._name,
    this._stripName,
    this._isMix,
    this._mixMembers,
  );
  final DesktopHost _host;
  final String _name;
  final String? Function(String key) _stripName;
  final bool Function(String key) _isMix;
  final Set<String> Function(String key) _mixMembers;

  bool _open = false, _polling = false, _disposed = false;

  /// Pages that show who may connect.
  int _watchers = 0;
  bool _readFailed = false;
  DateTime _polled = DateTime.fromMillisecondsSinceEpoch(0);

  /// Counts changes, so an answer to an older question is dropped.
  int _turn = 0;
  int? _paired;
  Map<String, dynamic> _status = const {};

  /// Also those that are away now.
  List<WaitingDevice> waiting = const [];

  /// What [waiting] was read at, while no other device can connect.
  (String, int)? _closedAt;
  (String, int) get _now => (_host.instanceId, _host.adminChanges);

  @override
  RemoteAccessView? access;
  @override
  JoinLink? link;
  String? _secret;

  /// Whether the app could join when the code was made.
  bool _forApp = false;
  @override
  DateTime? since;
  @override
  Duration lifetime = const Duration(minutes: 2);
  @override
  DateTime? joinedAt;
  @override
  RemoteRole role = RemoteRole.readOnly;
  @override
  Set<String> strips = const {};
  @override
  bool busy = false;
  @override
  String? error;

  @override
  String labelOf(RemoteControlTarget target) {
    final name = _stripName(target.key)?.trim() ?? '';
    return name.isEmpty ? target.label : name;
  }

  @override
  List<RemoteControlTarget> get mixes {
    final list = <RemoteControlTarget>[];
    final seen = <String>{};
    for (final target in access?.targets ?? const <RemoteControlTarget>[]) {
      if (target.source || !_isMix(target.key)) continue;
      // Both sides of a stereo mix are one choice.
      if (seen.add(target.key)) list.add(target);
      seen.addAll(_mixMembers(target.key));
    }
    return list;
  }

  @override
  Set<String> mixStrips(String key) => {
    key,
    for (final target in access?.targets ?? const <RemoteControlTarget>[])
      if (!target.source && _mixMembers(key).contains(target.key)) target.key,
  };

  @override
  bool get appAccess => _status['enabled'] == true;
  @override
  bool get passwordRequired => _status['password_required'] == true;
  @override
  bool get protectsNew =>
      role != RemoteRole.full &&
      access?.guardsNew == true &&
      access?.defaultRole == RemoteRole.full;
  @override
  String? get webAddress => _status['web_enabled'] == true
      ? (_status['web_urls'] as List?)?.whereType<String>().firstOrNull
      : null;
  @override
  String? get webLink => switch ((webAddress, _secret)) {
    (final address?, final secret?) when role != RemoteRole.full =>
      '$address#join=$secret',
    _ => null,
  };
  @override
  String? get webReason => _status['web_assets_available'] == true
      ? null
      : _reason('web_reason') ?? 'The browser app is not available here.';

  String? _reason(String key) => switch (_status[key]) {
    final String said => plainMessage(said),
    _ => null,
  };

  @override
  String? get appProblem =>
      appAccess ? null : _reason('app_reason');
  @override
  String? get webProblem =>
      webAddress != null ? null : _reason('web_reason');

  @override
  bool get complete {
    if (role != RemoteRole.musician) return true;
    final targets = access?.targets ?? const [];
    return targets.any((t) => t.source && strips.contains(t.key)) &&
        (_mixChosen || mixes.isEmpty && !targets.any((t) => t.mix));
  }

  bool get _mixChosen => mixes.any((t) => strips.contains(t.key));

  /// The strips of the mix that is the only one. Empty while there can be more
  /// that are not read yet.
  Set<String> get _onlyMix {
    if (mixes.length != 1) return const {};
    final strips = mixStrips(mixes.single.key);
    return access!.targets.every((t) => !t.mix || strips.contains(t.key))
        ? strips
        : const {};
  }

  @override
  void open({bool keep = false}) {
    _open = true;
    joinedAt = null;
    _paired = null;
    if (!keep) {
      role = RemoteRole.readOnly;
      strips = const {};
    }
    error = null;
    _drop();
    unawaited(_poll());
  }

  @override
  void close() {
    if (!_open) return;
    _open = false;
    _drop();
    unawaited(_end());
  }

  /// A code ends with the page it was shown on.
  Future<void> _end() => _ending = _sendEnd();
  Future<void> _ending = Future.value();
  Future<void> _sendEnd() async {
    try {
      await _host.remoteAdminRequest('pairing_end', body: const {});
    } catch (_) {
      // It ends by itself within its two minutes.
    }
  }

  void _drop() {
    _turn++;
    link = null;
    _secret = null;
    since = null;
  }

  @override
  void choose(RemoteRole role) {
    this.role = role;
    if (role == RemoteRole.musician && strips.isEmpty) {
      strips = {..._allSources, ..._onlyMix};
    }
    _choiceChanged();
  }

  @override
  void chooseStrips(Set<String> strips) {
    this.strips = Set.unmodifiable(strips);
    _choiceChanged();
  }

  Set<String> get _allSources => {
    for (final target in access?.targets ?? const <RemoteControlTarget>[])
      if (target.source) target.key,
  };

  void _choiceChanged() {
    error = null;
    // The code on the page has the former rights.
    _drop();
    _notify();
    unawaited(_end().then((_) => _poll()));
  }

  @override
  Future<void> applyAccess(RemoteAccessEdit edit) async {
    if (!edit.current(access)) {
      error = 'It changed meanwhile. Try again.';
      _notify();
      return;
    }
    await _switch('access', edit.body);
  }

  @override
  Future<void> removeDevice(String id) => _switch('revoke', {'client_id': id});

  @override
  Future<void> startAppAccess() => _switch('enable', {'ip': '0.0.0.0'});
  @override
  Future<void> startWebAccess() => _switch('web_enable', {});
  @override
  Future<void> stopAppAccess() => _switch('disable', {});
  @override
  Future<void> stopWebAccess() => _switch('web_disable', {});

  @override
  int? get appPort => appAccess ? _status['port'] as int? : null;

  @override
  Future<bool> setPassword(String password) async {
    if (busy) return false;
    await _switch('password', {'password': password});
    return error == null;
  }

  @override
  void watch() {
    _watchers++;
    error = null;
    unawaited(_read());
  }

  @override
  void unwatch() => _watchers--;

  Future<void> _read() async {
    if (_open) return _poll();
    if (_polling || _disposed) return;
    _polling = true;
    _polled = steadyNow();
    try {
      final status = await _host.remoteAdminRequest('status');
      final view = RemoteAccessView.read(
        await _host.remoteAdminRequest('clients'),
      );
      if (view == null) {
        throw const HostRequestException(
          'Quit OpenFader on this computer and open it again.',
        );
      }
      _seen(status);
      access = view;
      if (_readFailed) error = null;
      _readFailed = false;
    } catch (e) {
      _readFailed = true;
      error = _plain(e);
    } finally {
      _polling = false;
      _notify();
    }
  }

  Future<void> _switch(String action, Map<String, dynamic> body) async {
    if (busy) return;
    busy = true;
    error = null;
    _notify();
    try {
      await _host.remoteAdminRequest(action, body: body);
    } catch (e) {
      error = _plain(e);
    }
    busy = false;
    _notify();
    await (_open || _watchers > 0 ? _read() : _look());
  }

  /// From the shell loop.
  void tick() {
    final age = steadyNow().difference(_polled);
    if (_open) {
      if (age >= const Duration(seconds: 1)) unawaited(_poll());
    } else if (_watchers > 0) {
      if (age >= const Duration(seconds: 2)) unawaited(_read());
    } else if (age >= const Duration(seconds: 3) && _closedAt != _now) {
      unawaited(_look());
    }
  }

  /// Only sees who waits, while the page is closed.
  Future<void> _look() async {
    if (_polling || _disposed) return;
    _polling = true;
    _polled = steadyNow();
    final before = waiting, asked = _now;
    try {
      _seen(await _host.remoteAdminRequest('status'));
      _closedAt = appAccess || webAddress != null ? null : asked;
    } catch (_) {
      // The next look can answer.
    } finally {
      _polling = false;
    }
    if (_open) return _poll();
    if (!listEquals(waiting, before)) _notify();
  }

  void _seen(Map<String, dynamic> status) {
    _status = status;
    waiting = [
      if (status['waiting'] case final List rows)
        for (final row in rows)
          if (row case {'id': final String id, 'connected': final bool here})
            (id: id, name: row['name'] as String?, connected: here),
    ];
  }

  /// Reads the joined devices for an editor outside the page.
  Future<RemoteAccessView?> readAccess() async {
    error = null;
    try {
      access = RemoteAccessView.read(await _host.remoteAdminRequest('clients'));
    } catch (e) {
      error = _plain(e);
      return null;
    }
    return access;
  }

  Future<void> _poll() async {
    if (!_open || _polling || _disposed) return;
    _polling = true;
    _polled = steadyNow();
    final turn = _turn;
    try {
      final status = await _host.remoteAdminRequest('status');
      final view = RemoteAccessView.read(
        await _host.remoteAdminRequest('clients'),
      );
      if (_disposed || !_open || turn != _turn) return;
      if (view == null) {
        // The part that runs in the background is from before an update.
        throw const HostRequestException(
          'Quit OpenFader on this computer and open it again.',
        );
      }
      _seen(status);
      final before = access;
      access = view;
      if (before != null &&
          (before.driver != view.driver || before.epoch != view.epoch)) {
        // Other channels and mixes now.
        strips = role == RemoteRole.musician ? _allSources : const {};
        _drop();
        unawaited(_end());
      }
      // The mixes can be read later than the channels.
      if (role == RemoteRole.musician && !_mixChosen) {
        strips = {...strips, ..._onlyMix};
      }
      _count(status['paired']);
      if (!appAccess && webAddress == null) {
        _drop();
      } else if (_secret == null || _old || appAccess != _forApp) {
        await _renew();
      }
    } catch (e) {
      if (turn == _turn) error = _plain(e);
    } finally {
      _polling = false;
      _notify();
    }
  }

  bool get _old =>
      steadyNow().difference(since!) >=
      lifetime - const Duration(seconds: 5);

  /// A code that was used is gone. The next one is made at once.
  void _count(Object? paired) {
    if (paired is! int) return;
    if (_paired case final before? when paired > before) {
      joinedAt = steadyNow();
      _drop();
    }
    _paired = paired;
  }

  Future<void> _renew() async {
    // It would end the new code too.
    await _ending;
    final view = access;
    if (view == null || !complete || !_open) return;
    final turn = _turn;
    final answer = await _host.remoteAdminRequest(
      'pairing',
      body: {
        'role': role.wire,
        if (role == RemoteRole.full) 'confirmed': true,
        if (role == RemoteRole.musician) ...{
          'driver': view.driver,
          'epoch': view.epoch,
          'strips': [
            for (final target in view.targets)
              if (strips.contains(target.key)) target.key,
          ],
          'main_faders': false,
        },
      },
    );
    if (turn != _turn || !_open) return;
    if (answer case {
      'secret': final String secret,
      'fingerprint': final String fingerprint,
      'port': final int port,
      'expires_in': final int seconds,
      'hosts': final List hosts,
    }) {
      final addresses = hosts.whereType<String>();
      if (addresses.isEmpty && webAddress == null) {
        throw const HostRequestException('This computer is not on a network. Connect it to Wi-Fi or a cable.');
      }
      // One can be used between the last answer and this one.
      if (answer['paired'] case final int paired
          when paired > (_paired ?? paired)) {
        joinedAt = steadyNow();
        _paired = paired;
      }
      lifetime = Duration(seconds: seconds);
      since = steadyNow();
      _secret = secret;
      _forApp = appAccess;
      link = addresses.isEmpty
          ? null
          : JoinLink(
              hosts: addresses,
              port: port,
              fingerprint: fingerprint,
              secret: secret,
              name: _name,
            );
      error = null;
    } else {
      throw const HostRequestException('No code could be made. Trying again.');
    }
  }

  static String _plain(Object error) => error is HostRequestException
      ? plainError(error.message)
      : 'This computer did not answer. Trying again.';

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    close();
    _disposed = true;
    super.dispose();
  }
}
