// Shell-owned connection discovery, intent and recovery adapter.
import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../core/wifi_net.dart';
import '../connection/recovery.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import '../engine.dart';
import '../screens/connection.dart';
import 'store_adapter.dart';

class ShellConnectionStore extends ShellStoreAdapter
    implements ConnectionStore {
  ShellConnectionStore(super.app) {
    _lastError = app.visibleError;
    app.addListener(_settle);
    _recovery = ConnectionRecovery(_recover)..addListener(_recoveryChanged);
  }

  late final ConnectionRecovery _recovery;

  // Only view identifiers survive an automatic redial. Wait for the new
  // catalogue and row before exposing faders, including on a slow fill.
  ({
    RecoveryTarget target,
    String name,
    String model,
    String bank,
    String mix,
    String? output,
  })? _view;
  final _fillWait = Stopwatch();
  bool _viewUnavailable = false;
  bool get viewUnavailable => _viewUnavailable;
  bool get waitingForView => _view != null || _viewUnavailable;
  bool get recovering => _recovery.active ||
      _view != null && engine.connected ||
      engine.linkState == 'reconnecting' && !_recovery.exhausted;

  void acceptCurrentView() {
    if (!_viewUnavailable) return;
    _viewUnavailable = false;
    notifyListeners();
  }

  void _forgetView() {
    _view = null;
    _viewUnavailable = false;
    _fillWait
      ..stop()
      ..reset();
  }

  void _restoreView() {
    final view = _view;
    if (view == null) return;
    if (!_maySwitch || _probing || engine.linkState == 'offline' ||
        engine.linkState == 'disconnected') {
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

  void _recoveryChanged() {
    if (!isDisposed) notifyListeners();
  }

  bool get _maySwitch => engine.clientPolicy?.allowsSharedChanges != false;

  bool _blockedByServer() {
    if (_maySwitch) return false;
    _operationError = 'Mixer connections are managed by the host.';
    notifyListeners();
    return true;
  }

  void tickRecovery() {
    _restoreView();
    _recovery.tick(
      enabled: _maySwitch && PrefsService.instance.reconnectLast,
      busy: _probing,
      connected: engine.connected,
      state: engine.linkState,
      driver: engine.driver,
      host: engine.linkIp,
    );
  }

  Future<bool> _recover(RecoveryTarget target) async {
    final run = _connectionRun;
    final ready = await WifiNet.prepareConnection(target.host);
    if (isDisposed ||
        !_maySwitch ||
        run != _connectionRun ||
        !PrefsService.instance.reconnectLast ||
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
      _view ??= (
        target: target,
        name: engine.linkName,
        model: engine.model,
        bank: app.bank,
        mix: app.selectedMixId,
        output: app.outputProcessingTarget,
      );
    }
    app.clearErrors();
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
    _scanTimer?.cancel();
    super.dispose();
  }

  void _settle() {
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

  bool get _isSim => engine.driver == 'sim';

  @override
  String get title {
    if (_probing) return 'Connecting, ${_lastMixerType.label}';
    if (_recovery.active) return 'Reconnecting, ${engine.linkName}';
    if (engine.linkState == 'reconnecting') {
      return 'Connection lost, ${engine.linkName}';
    }
    if (_isSim && engine.connected) return 'Working offline';
    if (!isConnected) {
      return 'No mixer connected';
    }
    final link = engine.linkState.isEmpty ? '' : ', ${engine.linkState}';
    final name = engine.linkName.isEmpty ? '' : ', ${engine.linkName}';
    return 'Connected, desk ${engine.driver}$link$name';
  }

  @override
  String get sub {
    if (_probing) return _connectionProgress;
    if (_recovery.status.isNotEmpty) return _recovery.status;
    if (!isConnected) {
      return _isSim
          ? 'Simulator only - no desk hardware. Find a mixer or add one manually.'
          : 'driver=${engine.driver} - scan/probe the desk Wi-Fi.';
    }
    if (_isSim) {
      return 'SIMULATOR - ${engine.strips.length} strips, no desk hardware, '
          'link=${engine.linkState.isEmpty ? '-' : engine.linkState}';
    }
    return '${engine.strips.length} strips, '
        'link=${engine.linkState.isEmpty ? '-' : engine.linkState} '
        '${engine.linkName} ${engine.linkIp}';
  }

  @override
  bool get isConnected => engine.connected;

  @override
  bool get isOffline => engine.connected && _isSim;

  @override
  bool get scanning => _scanning;

  @override
  String get lastScan => _lastScan;

  // Failures persist until a good poll or the next scan or probe clears them.

  @override
  String? get scanError {
    if (_operationError != null) return _operationError;
    if (engine.serverDiscoveryError?.isNotEmpty == true) {
      return engine.serverDiscoveryError;
    }
    final e = app.visibleError;
    if (e.isEmpty) return null;
    final at = app.visibleErrorAt;
    final ts = at == null ? '' : ' (${_fmtTime(at)})';
    return '$e$ts';
  }

  @override
  String? get lastProbe => _lastProbe.isEmpty ? null : _lastProbe;

  @override
  MixerType get lastMixerType => _lastMixerType;

  @override
  String get connectionProgress => _connectionProgress;

  @override
  bool get probing => _probing;

  @override
  List<ConnDevice> get devices => [
    for (final d in engine.devices)
      ConnDevice(
        id: d.id,
        name: d.name,
        mixerType: MixerType.automatic,
        sub: [d.model, d.ip, d.firmware].where((s) => s.isNotEmpty).join(', '),
        state: d.state == 'connected' && !engine.connected
            ? 'available'
            : d.state,
        connected:
            engine.connected && engine.driver != 'sim' && d.ip == engine.linkIp,
      ),
    for (final server in engine.servers)
      ConnDevice(
        id: 'server:${server.id}',
        name: server.name,
        mixerType: MixerType.server,
        opensBrowser: server.opensBrowser,
        sub: 'OpenFader server, ${server.url}',
        state: 'available',
      ),
  ];

  @override
  String? get emptyText =>
      devices.isEmpty ? 'No connections found. Tap Discover.' : null;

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
      engine.driver == 'sim' || !engine.connected ? '' : engine.linkIp;

  @override
  String get linkInfo {
    final simTag = _isSim ? 'SIM (not a desk)' : 'desk';
    return '$simTag driver=${engine.driver} '
        'link=${engine.linkState.isEmpty ? '-' : engine.linkState} '
        '${engine.linkName}';
  }

  @override
  String get deskInfo => [
    engine.model,
    engine.firmware.isEmpty ? '' : 'FW ${engine.firmware}',
    engine.sampleRate == 0
        ? ''
        : '${engine.sampleRate % 1000 == 0 ? engine.sampleRate ~/ 1000 : (engine.sampleRate / 1000).toStringAsFixed(1)} kHz',
    '${engine.strips.length} strips',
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
          _operationError = 'Could not check discovery access. Try again.';
        }
        notifyListeners();
        return;
      }
      final prepared = await WifiNet.scanStart();
      if (!prepared && !isDisposed && _deviceRequest == request) {
        _scanning = false;
        _deviceRequest = null;
        _operationError = 'Could not prepare local network discovery. Check Wi-Fi and try again.';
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
          _operationError = 'The mixer check did not complete. Try again.';
          WifiNet.scanStop();
          notifyListeners();
        }
      });
    });
  }

  @override
  void probe(String addr, {MixerType mixerType = MixerType.automatic}) {
    // Ignore repeated submissions for the same pending target and type.

    if (_probing || addr.trim().isEmpty || _blockedByServer()) return;
    _cancelConnection();
    _lastProbe = addr.trim();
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
    _operationError = null;
    _connectionProgress = _lastMixerType == MixerType.automatic
        ? 'Connecting to $_lastProbe…'
        : 'Connecting to ${_lastMixerType.label} at $_lastProbe…';
    app.clearErrors();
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
        } catch (error) {
          _operationError = 'Could not resolve $_lastProbe: $error';
          return;
        }
      }
      if (cancelled()) return;
      if (!await WifiNet.prepareConnection(addr)) {
        _operationError =
            'Could not prepare the network connection to $addr. Check Wi-Fi or VPN access.';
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
        send(
          direct ? Cmds.connect(_lastMixerType.driver, addr) : Cmds.probe(addr),
        );
        // Wait for this handshake to finish before starting another connection.

        final deadline = DateTime.now().add(const Duration(seconds: 90));
        while (!cancelled() && DateTime.now().isBefore(deadline)) {
          if (connected() || app.visibleError.isNotEmpty) break;
          await Future<void>.delayed(const Duration(milliseconds: 100));
        }
        if (cancelled() || connected() || app.visibleError.isNotEmpty) break;
      }
      if (!cancelled() && !connected() && app.visibleError.isEmpty) {
        _operationError = direct
            ? 'Still waiting for ${_lastMixerType.label} at $_lastProbe after 90 seconds. '
                  'The connection may still complete; Retry starts a new connection.'
            : 'Still waiting for a supported mixer at $_lastProbe after 90 seconds. Retry starts a new connection.';
      }
    } catch (error) {
      if (!cancelled()) _operationError = 'Connection failed: $error';
    } finally {
      if (!cancelled()) {
        if (connected()) {
          final driver = _lastMixerType == MixerType.automatic
              ? engine.driver
              : _lastMixerType.driver;
          unawaited(_persistLastConnection(_lastProbe, driver, cancelled));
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
    _returningFromSettings = false;
    _scanAccess = null;
    _connectionRun++;
    _forgetView();
    _recovery.cancel();
    _probing = false;
    _connectionProgress = '';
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
