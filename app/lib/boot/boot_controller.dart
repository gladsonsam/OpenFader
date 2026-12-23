// Staged boot runs after the launch screen paints, one named step at a time.
// The native engine load runs after "Preparing interface" has painted because it is the slow step.
library;

import 'dart:io';

import 'package:flutter/foundation.dart';

import 'desktop_host.dart';
import 'remote_host.dart';

import '../core/timings.dart';
import '../engine.dart';
import '../ffi_engine.dart';
import '../settings/prefs.dart';
import '../shell/connection_store.dart';
import '../shell/last_view.dart';
import '../state/app_store.dart';
import 'fake_sim_engine.dart';

/// The connection to the last mixer, null when there is none to make, and the
/// recorder that has seen all its frames.
typedef OpenedMixer = ({
  ShellConnectionStore? connection,
  LastViewRecorder views,
});

class BootController extends ChangeNotifier {
  /// Saved settings are there once [settings] completes. The engine starts
  /// without them.
  BootController({EngineApi? api, this.settings})
      : _api = api,
        _isRealEngine = api != null;

  // Step labels in run order; the launch screen renders them as a checklist.
  static const steps = <String>[
    'Preparing the screen',
    'Loading the mixer engine',
    'Starting the mixer engine',
    'Reading saved settings',
  ];

  List<String> get stageLabels => kIsWeb
      ? const [
          'Preparing the screen',
          'Connecting to the server',
          'Starting the session',
          'Reading the mixer',
        ]
      : steps;

  int _step = 0;
  bool _running = false;
  bool _done = false;
  bool _disposed = false;
  String? _error;

  final Future<void>? settings;
  EngineApi? _api;
  AppStore? _store;
  bool _isRealEngine;
  OpenedMixer? _opened;

  /// What [start] has already asked for. The caller owns it from here on.
  OpenedMixer? takeOpened() {
    final opened = _opened;
    _opened = null;
    return opened;
  }

  void _dropOpened() {
    final opened = takeOpened();
    opened?.connection?.dispose();
    opened?.views.dispose();
  }

  // Index of the running step, or steps.length once done.
  int get step => _done ? steps.length : _step;

  String get status {
    if (_error != null) return 'Not started';
    if (_done) return 'Ready';
    return stageLabels[_step.clamp(0, stageLabels.length - 1)];
  }

  double get progress => _done ? 1.0 : _step / steps.length;

  bool get running => _running;
  bool get done => _done;

  String? get error => _error;

  EngineApi? get api => _api;
  AppStore? get store => _store;

  // False means the FAKE sim fallback; the shell banner keeps saying so loudly.
  bool get isRealEngine => _isRealEngine;

  /// Run all stages in order. Safe to call again after a failure (Retry):
  /// progress resets, retaining the loaded API and its successful boot client.
  Future<void> start() async {
    if (_running || _done || _disposed) return;
    _running = true;
    _done = false;
    _error = null;
    _step = 0;
    notifyListeners();
    AppStore? pendingStore;
    try {
      // Let the launch screen paint before the slow work starts.
      await Future<void>.delayed(Duration.zero);
      if (_disposed) return;

      _step = 1;
      notifyListeners();
      if (_api == null) {
        if (kIsWeb) {
          throw StateError(
              'Connect to the hosting server before starting the browser app.');
        }
        if (Platform.isMacOS || Platform.isWindows || Platform.isLinux) {
          _api = await DesktopHost.start();
          _isRealEngine = true;
        } else {
          final ffi = await FfiEngine.create();
          if (_disposed) return;
          _isRealEngine = ffi != null;
          _api = ffi ?? FakeSimEngine();
        }
      }
      final api = _api!;
      Timings.mark('engine-found');

      _step = 2;
      notifyListeners();
      final id = await api.boot();
      if (_disposed) return;

      _step = 3;
      notifyListeners();
      Timings.mark('engine-started');
      await settings;
      if (_disposed) return;
      final store = AppStore(api, id);
      pendingStore = store;
      await store.attach(id);
      if (_disposed) return;
      // AppStore records transport failures instead of throwing so the shell's
      // live poll loop can recover. During boot they must keep Retry visible.
      if (store.transportError.isNotEmpty) {
        throw StateError('Could not sync mixer state: ${store.transportError}');
      }
      store.setOnline(true);
      // The engine inside this app takes the mixer to connect to before the app
      // has read its offline one. A host first says what this device may do,
      // and access limits are reported by the shell.
      if (api is FfiEngine && PrefsService.instance.blockedAccess.isEmpty) {
        final views = LastViewRecorder(store);
        _opened = (connection: null, views: views);
        final connection = await ShellConnectionStore.openLast(api, store);
        _opened = (connection: connection, views: views);
        if (_disposed) return;
      }
      // One upfront drain paints strips on arrival instead of flashing one empty frame first.
      await store.pollMeters();
      // A mixer may be connected once the host has named its permissions.
      final waited = Stopwatch()..start();
      while (!_disposed &&
          api is! RemoteHost &&
          store.engine.clientPolicy?.waiting == true &&
          store.transportError.isEmpty &&
          waited.elapsed < const Duration(seconds: 2)) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
        await store.pollMeters();
      }
      if (_disposed) return;
      if (store.transportError.isNotEmpty) {
        throw StateError('Could not sync mixer state: ${store.transportError}');
      }
      _store = store;
      pendingStore = null; // The shell owns the successfully synced store.

      _done = true;
      Timings.mark('engine-synced');
    } catch (e) {
      if (!_disposed) _error = '$e';
    } finally {
      if (pendingStore != null || _disposed) _dropOpened();
      pendingStore?.dispose();
      _running = false;
      // One terminal notify covers both outcomes after _running clears so Retry rebuilds.
      if (!_disposed) notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    // An in-flight start disposes its pending store once the awaited work ends.
    // A successful store has already been handed to AppShell by BootGate.
    if (!_running) _dropOpened();
    super.dispose();
  }
}
