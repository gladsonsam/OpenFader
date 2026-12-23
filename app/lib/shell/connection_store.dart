// Shell-owned connection discovery, intent and recovery adapter.
import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../core/plain_error.dart';
import '../core/timings.dart';
import '../core/wifi_net.dart';
import '../connection/recovery.dart';
import '../settings/last_views.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import '../boot/remote_host.dart';
import '../engine.dart';
import '../state/app_store.dart';
import '../screens/connection.dart';
import 'last_view.dart';
import 'store_adapter.dart';

typedef _ConnectionView = ({
  RecoveryTarget target,
  String name,
  String model,
  String bank,
  String mix,
  String? output,
});

class ShellConnectionStore extends ShellStoreAdapter
    implements ConnectionStore {
  ShellConnectionStore(super.app) {
    _lastError = app.visibleError;
    app.addListener(_settle);
    app.addListener(_progress);
    engine.onLoadProgress = _onLoadProgress;
    _recovery = ConnectionRecovery(_recover)..addListener(_recoveryChanged);
  }

  late final ConnectionRecovery _recovery;

  // Only view identifiers survive an automatic redial. Wait for the new
  // catalogue and row before exposing faders, including on a slow fill.
  _ConnectionView? _view;

  /// [from] has the mix that goes on: this app, or the view from before.
  static _ConnectionView _viewOf(AppStore from, RecoveryTarget target) => (
    target: target,
    name: from.engine.linkName,
    model: from.engine.model,
    bank: from.bank,
    mix: from.selectedMixId,
    output: from.outputProcessingTarget,
  );
  final _fillWait = Stopwatch();

  /// A mixer that sends its faders slower than this opens without them.
  static const levelsLimit = Duration(seconds: 6);
  bool _viewUnavailable = false;
  bool get viewUnavailable => _viewUnavailable;
  bool get waitingForView => _view != null || _viewUnavailable || _refilling;
  bool get recovering => _recovery.active ||
      (_view != null || _refilling) && engine.connected ||
      engine.linkState == 'reconnecting' && !_recovery.exhausted;

  void acceptCurrentView() {
    if (!_viewUnavailable) return;
    _viewUnavailable = false;
    notifyListeners();
  }

  void _forgetView() {
    _view = null;
    _viewFromHost = false;
    _viewUnavailable = false;
    _fillWait
      ..stop()
      ..reset();
  }

  /// What was open over the last connection to a host.
  ({_ConnectionView view, int host})? _seen;

  /// A new connection to the host starts with the first bank and the main mix.
  /// The ones that were open come back.
  void _followHost() {
    final host = app.hostConnection;
    if (host == null) return;
    if (_seen case final seen? when seen.host != host) {
      _seen = null;
      _view ??= seen.view;
      _viewFromHost = _view == seen.view;
    }
    if (_view != null ||
        !engine.connected ||
        !engine.capsReady ||
        engine.noMixer ||
        engine.linkName.isEmpty ||
        engine.model.isEmpty) {
      return;
    }
    _seen = (
      view: _viewOf(app, (driver: engine.driver, host: engine.linkIp)),
      host: host,
    );
  }

  /// [_view] waits for the host. What this device may do does not matter then,
  /// and another mixer there starts with its own first page.
  bool _viewFromHost = false;

  void _restoreView() {
    final view = _view;
    if (view == null) return;
    // The new connection to the same mixer is still on its way.
    if (_probing) return;
    if (!_viewFromHost && !_maySwitch ||
        engine.linkState == 'offline' ||
        engine.linkState == 'disconnected' ||
        _viewFromHost && engine.noMixer) {
      _forgetView();
      notifyListeners();
      return;
    }
    if (!engine.connected) {
      _fillWait
        ..stop()
        ..reset();
      return;
    }
    _fillWait.start();
    final sameDesk = view.name.isNotEmpty &&
        view.model.isNotEmpty &&
        view.target.driver == engine.driver &&
        view.target.host == engine.linkIp &&
        engine.linkName == view.name &&
        engine.model == view.model;
    if (_viewFromHost && !sameDesk && engine.capsReady &&
        engine.linkName.isNotEmpty && engine.model.isNotEmpty) {
      _forgetView();
      notifyListeners();
      return;
    }
    final ready = sameDesk &&
        engine.capsReady &&
        engine.strips.isNotEmpty &&
        app.busRows.any((row) => row.id == view.mix) &&
        app.banks.any((bank) => bank.key == view.bank) &&
        (view.output == null || app.outputTargets.containsKey(view.output));
    if (!ready && _fillWait.elapsed < const Duration(seconds: 8)) return;
    _forgetView();
    if (ready) {
      app.setBank(view.bank);
      app.selectBus(view.mix);
      if (view.output != null) app.openOutputProcessing(view.output!);
    }
    _viewUnavailable = !ready ||
        app.selectedMixId != view.mix ||
        app.outputProcessingTarget != view.output;
    notifyListeners();
  }

  /// The connection was lost or made anew, and the mixer has not sent its
  /// faders and mutes again. Until then there is nothing to show but the view
  /// from before.
  bool _refilling = false;

  /// The engine session whose faders and mutes were read last.
  int? _readSession;
  final _refillWait = Stopwatch();

  void _watchRefill() {
    // A failed attempt says "disconnected" too, so that ends nothing.
    if (engine.noMixer) {
      _refilling = false;
      _readSession = null;
    } else if (engine.linkState == 'reconnecting' ||
        _readSession != null && _readSession != engine.session) {
      _refilling = true;
    }
    final ready =
        engine.connected && engine.loadProgress?.levelsReady == true;
    if (ready) _readSession = engine.session;
    if (!_refilling || !engine.connected || engine.mixerSilent) {
      _refillWait
        ..stop()
        ..reset();
      return;
    }
    _refillWait.start();
    if (ready || _refillWait.elapsed > levelsLimit) {
      _refilling = false;
      _readSession = engine.session;
      notifyListeners();
    }
  }

  /// The attempts of [_recovery] are used up. The shell looks for the mixer from
  /// then on and calls [checkConnection] when it is back.
  bool get recoveryStopped => _recovery.exhausted;

  /// Finds out now whether the mixer still answers: the app shows again, or the
  /// network is another one. If it does not, a new connection starts at once.
  void checkConnection() {
    if (engine.noMixer || !_maySwitch) return;
    _recovery.hurry();
    if (engine.connected || engine.linkState == 'reconnecting') requestInfo();
  }

  /// Coming back to the app asks for the connection, whatever the preference is.
  bool get _mayRecover =>
      _maySwitch &&
      (PrefsService.instance.reconnectLast || _recovery.hurried);

  void _recoveryChanged() {
    if (!isDisposed) notifyListeners();
  }

  bool get _maySwitch => engine.clientPolicy?.allowsSharedChanges != false;

  /// What this device may do is not known yet, which is not a refusal.
  bool get _waitingForRights => engine.clientPolicy?.waiting == true;

  /// A search that was asked for before the rights were known.
  void Function()? _searchWhenReady;

  bool _blockedByServer() {
    if (_maySwitch) return false;
    _operationError = _waitingForRights
        ? 'OpenFader is still starting. Try again in a moment.'
        : 'The computer you joined chooses the mixer.';
    notifyListeners();
    return true;
  }

  void tickRecovery() {
    if (!_waitingForRights) {
      final search = _searchWhenReady;
      _searchWhenReady = null;
      search?.call();
    }
    _followHost();
    _restoreView();
    _watchRefill();
    _watchProgress();
    _recovery.tick(
      enabled: _mayRecover,
      busy: _probing,
      connected: engine.connected,
      state: engine.linkState,
      // Nothing is lost while there is no mixer.
      driver: engine.noMixer ? 'sim' : engine.driver,
      host: engine.linkIp,
    );
  }

  Future<bool> _recover(RecoveryTarget target) async {
    final run = _connectionRun;
    final ready = await WifiNet.prepareConnection(target.host);
    if (isDisposed ||
        !_mayRecover ||
        run != _connectionRun ||
        _probing ||
        engine.driver != target.driver ||
        engine.linkIp.isNotEmpty && engine.linkIp != target.host) {
      return false;
    }
    // The engine can recover, or the operator can leave, while the OS
    // prepares the network. Neither case calls for a new handshake.
    if (engine.connected) return engine.linkIp == target.host;
    if (engine.linkState == 'offline' || engine.linkState == 'disconnected') {
      return false;
    }
    if (!ready) {
      throw StateError(
        'Could not prepare the network route to ${target.host}.',
      );
    }
    if (engine.linkIp == target.host && engine.capsReady) {
      _view ??= _viewOf(app, target);
    }
    app.clearErrors();
    unawaited(_readNames(_lastProbe));
    await app.sendCommand(Cmds.connect(target.driver, target.host));
    return !isDisposed &&
        run == _connectionRun &&
        engine.connected &&
        engine.driver == target.driver &&
        engine.linkIp == target.host;
  }

  bool _scanning = false;
  String _lastScan = 'never';
  Timer? _scanTimer;

  // Desk unicast can be lost, so one probe shot is not enough.

  String _lastProbe = '';
  MixerType _lastMixerType = MixerType.automatic;
  String _connectionProgress = '';
  int _connectionRun = 0;
  int get connectionRun => _connectionRun;
  bool _probing = false;

  /// The last mixer is about to be connected again, as the app opens.
  bool _opening = false;
  Completer<void>? _progressed;

  final ValueNotifier<LoadProgress?> loadProgress = ValueNotifier(null);

  /// How much of the page that opens has been read, and whether that is all.
  /// The shell knows the page. Until then the levels have to do.
  ({bool read, double part}) Function()? page;

  @override
  final ValueNotifier<double> opening = ValueNotifier(0);

  /// A mixer answers. Until then the engine describes its offline one.
  bool get reached => engine.connected && !engine.noMixer;

  /// How far a mixer is: found, open, and then as much as [page] says.
  double partOf(({bool read, double part})? page) => !reached
      ? engine.loadProgress?.stage == 'opening'
            ? .12
            : .05
      : .2 + .8 * (page?.part ?? (engine.loadProgress?.fraction ?? 0) * .4);

  void _advance() {
    if (!_probing || isDisposed) return;
    final part = partOf(reached ? page?.call() : null);
    if (part > opening.value) opening.value = part;
  }

  void _onLoadProgress() {
    loadProgress.value = engine.loadProgress;
    if (engine.loadProgress case final load?) Timings.mark('load-${load.stage}');
    if (engine.loadProgress?.finished == true && engine.linkIp.isNotEmpty) Timings.mark('all-read');
    if (engine.loadProgress?.finished == true) app.rememberNames(null);
    _advance();
    _progress();
  }

  /// Shown until the mixer has sent its own.
  Future<void> _readNames(String addr) async {
    app.rememberNames(null);
    final run = _connectionRun, before = engine.loadProgress;
    final view = await LastViews.read(addr);
    if (view == null || isDisposed || run != _connectionRun) return;
    final load = engine.loadProgress;
    if (load?.finished == true && !identical(load, before)) return;
    app.rememberNames(LastView.names(view));
  }

  String _targetName = '';
  @override
  String get targetName => _targetName.isEmpty ? _lastProbe : _targetName;

  // A step that lasts longer than it should gets a reason and a next step.
  final _stepWait = Stopwatch();
  (String, int)? _stepSeen;
  String _progressHint = '';
  @override
  String get progressHint => _progressHint;

  @override
  String get progressStep => !probing
      ? ''
      : switch (engine.loadProgress?.stage) {
          null || '' || 'finding' => 'Looking for the mixer',
          'opening' => 'Opening the connection',
          _ => 'Reading the mixer',
        };

  /// Runs on the shell's loop, so waiting needs no timer of its own.
  void _watchProgress() {
    final at = engine.loadProgress;
    if (!probing) {
      if (_progressHint.isEmpty) return;
      _stepSeen = null;
      _progressHint = '';
      notifyListeners();
      return;
    }
    final seen = (at?.stage ?? '', at?.done ?? 0);
    if (seen != _stepSeen) {
      final next = seen.$1 != _stepSeen?.$1;
      _stepSeen = seen;
      if (next) notifyListeners();
      _stepWait
        ..reset()
        ..start();
    }
    final hint = _stepWait.elapsed < const Duration(seconds: 3)
        ? ''
        : switch (at?.stage) {
            null || '' || 'finding' =>
              'No answer yet. Check that the mixer is on, that this device '
                  'is on the same Wi-Fi, and that the address is right.',
            'opening' =>
              'The mixer is slow to open a connection. Close other apps that '
                  'control it, or move closer to the router.',
            _ =>
              'The mixer stopped answering. Check the Wi-Fi signal. Reading '
                  'goes on by itself when it answers.',
          };
    if (hint == _progressHint) return;
    _progressHint = hint;
    notifyListeners();
  }

  void _progress() {
    final waiting = _progressed;
    if (waiting != null && !waiting.isCompleted) waiting.complete();
  }

  /// The next engine update, or [limit] at the latest.
  Future<void> _nextProgress(Duration limit) async {
    final next = _progressed = Completer<void>();
    try {
      await next.future.timeout(limit, onTimeout: () {});
    } finally {
      if (identical(_progressed, next)) _progressed = null;
    }
  }

  // Scanning ends on an engine answer; the timer is only a fallback so the spinner cannot stick.

  String _lastError = '';
  String? _deviceRequest;
  String? _operationError;
  final Map<String, String> _checks = {};
  final Map<String, String> _canonicalHosts = {};

  @override
  void dispose() {
    _connectionRun++;
    _forgetView();
    _recovery.dispose();
    app.removeListener(_settle);
    app.removeListener(_progress);
    engine.onLoadProgress = null;
    loadProgress.dispose();
    opening.dispose();
    _scanTimer?.cancel();
    super.dispose();
  }

  (String, String, String)? _reported;

  /// A mixer that was added by its address gets the name that it reports.
  void _saveReported() {
    if (!reached || engine.linkState != 'connected') return;
    final host = canonicalHost(engine.linkIp);
    if (host.isEmpty) return;
    final saved = RecentMixers.instance.items
        .where((row) => canonicalHost(row.addr) == host)
        .firstOrNull;
    if (saved == null) {
      _reported = null;
      return;
    }
    final model = engine.model.trim(), name = engine.linkName.trim();
    // Before its name is read, the link has the model in its place.
    final report = (saved.addr, name == model ? '' : name, model);
    if (model.isEmpty || report == _reported) return;
    _reported = report;
    unawaited(
      RecentMixers.instance
          .report(saved.addr, name: report.$2, model: model)
          .catchError((Object _) {}),
    );
  }

  void _settle() {
    _watchRefill();
    _saveReported();
    if (!_maySwitch && (_scanning || _probing)) {
      _cancelConnection();
      if (_scanning) {
        _deviceRequest = null;
        _scanning = false;
        _scanTimer?.cancel();
        unawaited(WifiNet.scanStop());
      }
      _blockedByServer();
    }
    final complete = engine.deviceOperationComplete;
    if (_lookRequest != null && complete?['request_id'] == _lookRequest) {
      _lookedAt(complete!);
    }
    if (_deviceRequest != null && complete?['request_id'] == _deviceRequest) {
      _deviceRequest = null;
      _scanning = false;
      _scanTimer?.cancel();
      _operationError = complete?['error'] as String?;
      for (final result in complete?['results'] as List? ?? const []) {
        if (result is Map && result['addr'] is String) {
          final host = (result['addr'] as String).trim().toLowerCase();
          _checks[host] = '${result['status']}';
          final device = result['device'];
          if (device is Map && device['ip'] is String) {
            _canonicalHosts[host] = (device['ip'] as String).toLowerCase();
          }
        }
      }
      final found = engine.devices.length + engine.servers.length;
      _lastScan =
          '${complete?['operation']}, $found ${found == 1 ? 'connection' : 'connections'}, ${_fmtTime(DateTime.now())}';
      WifiNet.scanStop();
      notifyListeners();
    }
    final err = app.visibleError;
    if (_scanning && err.isNotEmpty && err != _lastError) {
      _scanning = false;
      _deviceRequest = null;
      _scanTimer?.cancel();
      WifiNet.scanStop();
      notifyListeners();
    }
    _lastError = err;
  }

  static String _fmtTime(DateTime t) => t.toIso8601String().substring(11, 19);

  bool get _isSim => engine.noMixer;

  @override
  String get title {
    if (_probing) return 'Connecting, ${_lastMixerType.label}';
    if (_recovery.active) return 'Reconnecting, ${engine.linkName}';
    if (engine.linkState == 'reconnecting') {
      return 'Connection lost, ${engine.linkName}';
    }
    if (_isSim && engine.connected) {
      return engine.prepared ? engine.linkName : 'Working offline';
    }
    if (!isConnected) {
      return 'No mixer connected';
    }
    final name = engine.linkName.isEmpty ? engine.model : engine.linkName;
    return name.isEmpty ? 'Mixer' : name;
  }

  @override
  String get sub {
    if (_probing) return _connectionProgress;
    if (_recovery.status.isNotEmpty) return _recovery.status;
    if (!isConnected) return '';
    if (_isSim) return 'Nothing is sent to a mixer.';
    return [
      'Connected',
      if (engine.model != engine.linkName) engine.model,
      engine.linkIp,
    ].where((s) => s.isNotEmpty).join(', ');
  }

  @override
  bool get isConnected => engine.connected;

  @override
  bool get isOffline => engine.connected && _isSim;

  @override
  bool get showOpen => engine.connected && engine.prepared;

  @override
  bool get scanning => _scanning;

  @override
  String get lastScan => _lastScan;

  // Failures persist until a good poll or the next scan or probe clears them.

  @override
  String? get scanError {
    if (_operationError case final error?) return _withNextStep(plainError(error));
    if (engine.serverDiscoveryError?.isNotEmpty == true) {
      return engine.serverDiscoveryError;
    }
    final error = app.visibleError;
    // A mixer that answers again has made this one untrue.
    if (error.isEmpty || engine.connected && error.startsWith('no reply')) {
      return null;
    }
    return _plainFailure;
  }

  @override
  String? get lastProbe => _lastProbe.isEmpty ? null : _lastProbe;

  @override
  MixerType get lastMixerType => _lastMixerType;

  @override
  String get connectionProgress => _connectionProgress;

  @override
  bool get probing => _probing || _opening;

  @override
  List<ConnDevice> get devices => [
    for (final d in engine.devices)
      ConnDevice(
        id: d.id,
        name: d.name,
        mixerType: MixerType.automatic,
        model: d.model,
        sub: [d.model, d.ip, d.firmware].where((s) => s.isNotEmpty).join(', '),
        state: d.state == 'connected' && !engine.connected
            ? 'available'
            : d.state,
        connected:
            engine.connected && !engine.noMixer && d.ip == engine.linkIp,
      ),
    for (final server in engine.servers)
      ConnDevice(
        id: 'server:${server.id}',
        name: server.name,
        mixerType: MixerType.server,
        opensBrowser: server.opensBrowser,
        sub: 'OpenFader computer, ${server.url}',
        state: 'available',
      ),
  ];

  @override
  String hostOf(String id) {
    for (final server in engine.servers) {
      if ('server:${server.id}' == id) return server.url;
    }
    for (final d in engine.devices) {
      if (d.id == id) return d.ip;
    }
    return '';
  }

  @override
  String canonicalHost(String host) {
    final normalized = host.trim().toLowerCase();
    final uri = Uri.tryParse(normalized);
    if (uri != null && uri.scheme == 'https' && uri.path == '/') {
      return uri.replace(path: '').toString();
    }
    return _canonicalHosts[normalized] ?? normalized;
  }

  @override
  String get connectedHost =>
      engine.noMixer || !engine.connected ? '' : engine.linkIp;

  @override
  String get linkInfo {
    if (_isSim && engine.connected) return 'Offline mixer';
    if (engine.linkState == 'reconnecting') return 'Reconnecting';
    return isConnected ? 'Connected' : 'Not connected';
  }

  @override
  String get deskInfo => [
    engine.model,
    engine.firmware.isEmpty ? '' : 'FW ${engine.firmware}',
    engine.sampleRate == 0
        ? ''
        : '${engine.sampleRate % 1000 == 0 ? engine.sampleRate ~/ 1000 : (engine.sampleRate / 1000).toStringAsFixed(1)} kHz',
    if (engine.strips.isNotEmpty) '${engine.strips.length} strips',
  ].where((s) => s.isNotEmpty).join(', ');

  @override
  int get clientCount => engine.clientCount;

  @override
  List<String> get writers => engine.writers;

  bool _returningFromSettings = false;
  ScanAccess? _scanAccess;

  @override
  String? get discoveryPermissionHint => switch (_scanAccess) {
    ScanAccess.nearbyBlocked => 'Allow Nearby devices under Permissions to find mixers.',
    ScanAccess.locationBlocked => 'Allow Location under Permissions to find mixers.',
    _ => null,
  };

  @override
  bool get searchRefused => _scanAccess == ScanAccess.denied;

  @override
  Future<void> openDiscoverySettings() async {
    if (_returningFromSettings || discoveryPermissionHint == null) return;
    _returningFromSettings = true;
    if (!await WifiNet.openPermissionSettings() && !isDisposed) {
      _returningFromSettings = false;
      _operationError = 'Could not open Android settings. Check OpenFader permissions.';
      notifyListeners();
    }
  }

  void resumeDiscovery() {
    if (!_returningFromSettings) return;
    _returningFromSettings = false;
    unawaited(scanIfAllowed());
  }

  static const _lookEvery = Duration(seconds: 5);
  final _looked = Stopwatch()..start();
  String? _lookRequest;
  VoidCallback? _found;

  /// Asks now and then whether the last mixer is back, one read-only packet
  /// for each kind of mixer. Nothing shows it. The shell calls this on its poll.
  void look({required bool enabled, required VoidCallback found}) {
    if (!enabled || probing || _scanning || _lastProbe.isEmpty || !_maySwitch) {
      _lookRequest = null;
      _looked.reset();
      return;
    }
    if (_looked.elapsed < _lookEvery) return;
    _looked.reset();
    _found = found;
    final request = 'look-${DateTime.now().microsecondsSinceEpoch}';
    _lookRequest = request;
    final host = _lastProbe;
    WifiNet.prepareConnection(canonicalHost(host)).then((_) {
      if (!isDisposed && _lookRequest == request) {
        send(Cmds.refreshDevices(request, [host]));
      }
    });
  }

  void _lookedAt(Map<String, dynamic> complete) {
    _lookRequest = null;
    for (final result in complete['results'] as List? ?? const []) {
      if (result case {'status': 'available', 'device': final Map device}) {
        final id = '${device['id']}';
        if (_lastMixerType == MixerType.automatic ||
            id.startsWith('${_lastMixerType.driver}-')) {
          _found?.call();
        }
      }
    }
  }

  @override
  Future<void> scanIfAllowed() async {
    final run = _connectionRun;
    if (_scanning || _probing) return;
    final access = await WifiNet.scanAccess(request: false);
    if (isDisposed || run != _connectionRun || access != ScanAccess.granted) return;
    _findDevices(authorized: true);
  }

  @override
  void scan() => _findDevices();

  @override
  String? checkStatusOf(String host) => _checks[host.trim().toLowerCase()];

  void _findDevices({List<String>? hosts, bool authorized = false}) {
    if (_waitingForRights) {
      _searchWhenReady = () => _findDevices(hosts: hosts, authorized: authorized);
      return;
    }
    if (_scanning || _probing || _blockedByServer()) return;
    _scanning = true;
    _scanAccess = null;
    _operationError = null;
    _lastError = app.visibleError;
    app.clearErrors();
    final request = 'devices-${DateTime.now().microsecondsSinceEpoch}';
    _deviceRequest = request;
    if (hosts == null) {
      engine.serverDiscoveryRequest = request;
      engine.serverDiscoveryError = null;
    }
    notifyListeners();
    final access = authorized
        ? Future.value(ScanAccess.granted)
        : WifiNet.scanAccess(request: true);
    access.then((result) async {
      if (isDisposed || _deviceRequest != request) return;
      if (result != ScanAccess.granted) {
        _scanning = false;
        _deviceRequest = null;
        _scanAccess = result;
        if (result == ScanAccess.unavailable) {
          _operationError = 'The search did not start. Try again.';
        }
        notifyListeners();
        return;
      }
      final prepared = await WifiNet.scanStart();
      if (!prepared && !isDisposed && _deviceRequest == request) {
        _scanning = false;
        _deviceRequest = null;
        _operationError = 'The search did not start. Turn on Wi-Fi and try again.';
        notifyListeners();
        return;
      }
      if (isDisposed || _deviceRequest != request) {
        await WifiNet.scanStop();
        return;
      }
      send(
        hosts == null
            ? Cmds.discoverDevices(request)
            : Cmds.refreshDevices(request, hosts),
      );
      // Permission dialogs can take arbitrarily long. Start the network
      // budget only after the user grants access and the request is sent.
      _scanTimer?.cancel();
      _scanTimer = Timer(const Duration(seconds: 10), () {
        if (_scanning && _deviceRequest == request) {
          _scanning = false;
          _deviceRequest = null;
          _operationError = 'The search took too long. Try again.';
          WifiNet.scanStop();
          notifyListeners();
        }
      });
    });
  }

  @override
  void probe(
    String addr, {
    MixerType mixerType = MixerType.automatic,
    String name = '',
    AppStore? keepMix,
  }) {
    // Ignore repeated submissions for the same pending target and type.

    if (_probing || addr.trim().isEmpty || _blockedByServer()) return;
    final engine = keepMix?.engine;
    final view = engine == null || !engine.capsReady
        ? null
        : _viewOf(keepMix!, (driver: engine.driver, host: engine.linkIp));
    _cancelConnection();
    _view = view;
    _lastProbe = addr.trim();
    _targetName = name.trim().isEmpty ? _savedName(_lastProbe) : name.trim();
    _lastMixerType = mixerType;
    unawaited(_probeLoop(_lastProbe));
  }

  // Explicit Retry preserves the selected type; automatic recovery uses the active provider key.

  @override
  Future<void> retryProbe() {
    if (_blockedByServer()) return Future.value();
    _cancelConnection();
    return _probeLoop(_lastProbe.isNotEmpty ? _lastProbe : engine.linkIp);
  }

  Future<void> _probeLoop(String addr) async {
    if (addr.isEmpty || _probing || isDisposed) return;
    final run = ++_connectionRun;
    final direct = _lastMixerType != MixerType.automatic;
    bool cancelled() => isDisposed || run != _connectionRun;
    bool connected() =>
        engine.connected &&
        engine.linkIp == addr &&
        (!direct || engine.driver == _lastMixerType.driver);
    _probing = true;
    _stepSeen = null;
    engine.loadProgress = null;
    opening.value = 0;
    _advance();
    _operationError = null;
    _connectError = null;
    _connectionProgress = _lastMixerType == MixerType.automatic
        ? 'Connecting to $_lastProbe…'
        : 'Connecting to ${_lastMixerType.label} at $_lastProbe…';
    app.clearErrors();
    unawaited(_readNames(_lastProbe));
    notifyListeners();
    try {
      if (cancelled()) return;
      // Browser clients delegate network addressing to the host engine.
      if (!kIsWeb && InternetAddress.tryParse(addr) == null) {
        try {
          final resolved = await InternetAddress.lookup(addr)
              .timeout(const Duration(seconds: 5));
          if (resolved.isEmpty) throw StateError('No address found');
          final target = resolved
              .firstWhere(
                (ip) => ip.type == InternetAddressType.IPv4,
                orElse: () => resolved.first,
              )
              .address;
          _canonicalHosts[addr.toLowerCase()] = target;
          addr = target;
        } catch (_) {
          _operationError =
              'This name was not found on the network. Check it, or use the address in numbers, such as 192.168.1.20.';
          return;
        }
      }
      if (cancelled()) return;
      if (!await WifiNet.prepareConnection(addr)) {
        _operationError =
            'This device could not reach the mixer. Turn on Wi-Fi and join the network of the mixer.';
        return;
      }
      if (cancelled()) return;
      // One handshake only: restarting while a desk streams its initial state
      // prevents slower protocols from ever finishing (including auto-detected ones).
      const attempts = 1;
      for (var i = 0; i < attempts; i++) {
        _connectionProgress = direct
            ? 'Connecting to ${_lastMixerType.label} at $_lastProbe…'
            : 'Connecting to mixer at $_lastProbe…';
        notifyListeners();
        Timings.mark('connect-sent');
        send(
          direct ? Cmds.connect(_lastMixerType.driver, addr) : Cmds.probe(addr),
        );
        // Wait for this handshake to finish before starting another connection.
        final waited = Stopwatch()..start();
        final linked = Stopwatch();
        while (!cancelled() && waited.elapsed < const Duration(seconds: 90)) {
          if (app.visibleError.isNotEmpty) break;
          if (connected()) {
            // Open the mixer with all that its page shows in place. One that
            // reads too slowly opens anyway, and fills in from there.
            engine.mixerSilent ? linked.stop() : linked.start();
            _advance();
            final at = engine.loadProgress;
            if (at == null ||
                at.levelsReady && page?.call().read != false ||
                linked.elapsed > levelsLimit) {
              break;
            }
          }
          // The last values of a page come after the levels.
          await _nextProgress(
            Duration(milliseconds: linked.isRunning ? 50 : 500),
          );
        }
        if (cancelled() || connected() || app.visibleError.isNotEmpty) break;
      }
      if (!cancelled() && !connected() && app.visibleError.isEmpty) {
        _operationError = direct
            ? 'No ${_lastMixerType.label} answered. Check the mixer type and address.'
            : 'No supported mixer answered. Check the address.';
      }
    } catch (error) {
      if (!cancelled()) _operationError = plainError(error);
    } finally {
      if (!cancelled()) {
        if (connected()) {
          Timings.mark('faders-read');
          final driver = _lastMixerType == MixerType.automatic
              ? engine.driver
              : _lastMixerType.driver;
          unawaited(_persistLastConnection(_lastProbe, driver, cancelled));
        } else {
          _connectError = _connectFailure();
        }
        _probing = false;
        _connectionProgress = '';
        notifyListeners();
      }
    }
  }

  // A settled hardware handshake re-arms cold-start reconnect so the next
  // launch can redial without asking. Failures here stay silent: the Link
  // tab already shows the engine error, and persistence must never break
  // the probing state machine.
  Future<void> _persistLastConnection(
    String addr,
    String driver,
    bool Function() cancelled,
  ) async {
    try {
      if (cancelled()) return;
      await RecentMixers.rememberLastConnection(addr, driver);
      if (cancelled()) return;
      await PrefsService.instance.setLastMixerAddr(addr);
      if (cancelled()) return;
      await PrefsService.instance.setReconnectArmed(true);
    } catch (_) {
      // Persistence is best-effort; the live session is already up.
    }
  }

  void _cancelConnection() {
    _searchWhenReady = null;
    _returningFromSettings = false;
    _scanAccess = null;
    _connectionRun++;
    _forgetView();
    _recovery.cancel();
    _connectError = null;
    _opening = false;
    _probing = false;
    _connectionProgress = '';
  }

  /// Connects to the last mixer as the app opens. Null when the shell has to
  /// decide first, or when there is nothing to connect to.
  static Future<ShellConnectionStore?> openLast(
    EngineApi api,
    AppStore store,
  ) async {
    final prefs = PrefsService.instance;
    final addr = prefs.lastMixerAddr;
    if (api is RemoteHost ||
        !prefs.reconnectLast ||
        !prefs.reconnectArmed ||
        addr.isEmpty ||
        store.engine.clientPolicy?.waiting == true) {
      return null;
    }
    final driver = await RecentMixers.savedDriverFor(addr);
    if (driver == MixerType.server.driver) return null;
    return ShellConnectionStore(store)
      ..probe(addr, mixerType: MixerType.fromDriver(driver));
  }

  /// The mixer that was asked for is connected and its faders are in.
  bool get arrived =>
      engine.connected &&
      !engine.noMixer &&
      engine.linkIp.isNotEmpty &&
      !probing &&
      canonicalHost(engine.linkIp) == canonicalHost(_lastProbe);

  /// Reads what the mixer sends before there is a shell to do it. Ends when the
  /// connection is open, has failed, or takes longer than [limit].
  Future<void> opened(Duration limit) async {
    final waited = Stopwatch()..start();
    while (_probing && !isDisposed && waited.elapsed < limit) {
      await app.pollMeters();
      await Future<void>.delayed(
        app.pollBehind ? Duration.zero : const Duration(milliseconds: 20),
      );
    }
  }

  void openWith(String addr) {
    _lastProbe = addr;
    _targetName = _savedName(addr);
    _opening = true;
  }

  void openWithout() {
    if (!_opening) return;
    _opening = false;
    notifyListeners();
  }

  String _savedName(String addr) {
    final host = canonicalHost(addr);
    for (final row in RecentMixers.instance.items) {
      if (canonicalHost(row.addr) == host) return row.name.trim();
    }
    return '';
  }

  @override
  void cancelProbe() {
    if (!probing) return;
    _cancelConnection();
    engine.loadProgress = null;
    unawaited(WifiNet.unbindWifi());
    send(Cmds.disconnect());
    notifyListeners();
  }

  /// Another attempt at the same mixer takes the place of this one, which
  /// keeps its connection until then.
  void leaveAttempt() {
    if (_probing) _cancelConnection();
  }

  String? _connectError;
  @override
  String? get connectError => probing ? null : _connectError;

  String _connectFailure() => switch (_operationError) {
    final error? => _withNextStep(plainError(error)),
    null => _plainFailure,
  };

  String get _plainFailure => _withNextStep(
    plainError(
      app.visibleError,
      // A mixer has places for a few apps, and does not say that it is full.
      fallback:
          'The connection did not work. Close other apps that control the '
          'mixer, then try again.',
    ),
  );

  /// What to do about a failure that only says what it is.
  static String _withNextStep(String failure) => switch (failure) {
    'This device is not on a network.' ||
    'The connection was lost.' ||
    'There was no answer in time.' =>
      '$failure Turn on Wi-Fi and join the network of the mixer.',
    'Nothing answered at that address.' =>
      '$failure Check the address, and that the mixer is on.',
    'That address was not found on this network.' =>
      '$failure Check it, and the Wi-Fi.',
    'This device did not allow it.' =>
      '$failure Allow OpenFader to use the network in the device settings.',
    _ => failure,
  };

  @override
  void dismissConnectError() {
    _connectError = null;
    _operationError = null;
    app.clearErrors();
    notifyListeners();
  }

  @override
  void connectDevice(String id) {
    if (_probing || _blockedByServer()) return;
    final host = hostOf(id);
    if (host.isNotEmpty) {
      final device = devices.firstWhere((d) => d.id == id);
      if (device.mixerType == MixerType.server) return;
      probe(host, mixerType: device.mixerType);
      return;
    }
    _cancelConnection();
    send(Cmds.connectDevice(id));
  }

  @override
  void connectSim() {
    if (_blockedByServer()) return;
    _cancelConnection();
    unawaited(WifiNet.unbindWifi());
    send(Cmds.connectSim());
  }

  /// Opens a model without a mixer, to make a show for it.
  void openShow(String driver, String model, {bool fresh = false}) {
    if (_blockedByServer()) return;
    _cancelConnection();
    unawaited(WifiNet.unbindWifi());
    send(Cmds.offline(driver, model, fresh: fresh));
  }

  @override
  void disconnect() {
    if (_blockedByServer()) return;
    _cancelConnection();
    // Explicit leave: the next cold start must not redial this desk.
    unawaited(PrefsService.instance.setReconnectArmed(false));
    unawaited(WifiNet.unbindWifi());
    send(Cmds.disconnect());
  }

  @override
  void requestInfo() => send(Cmds.info());
}
