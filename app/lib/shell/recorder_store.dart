import 'package:flutter/foundation.dart'
    show kIsWeb, debugPrint, Listenable, ValueNotifier;
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../core/steady_clock.dart';
import '../boot/desktop_host.dart';
import 'dart:math';
import 'dart:typed_data';
import 'package:flutter/services.dart';
import '../screens/recorder.dart';
import '../core/remote_access.dart';
import '../boot/host_transport.dart';
import '../boot/remote_host.dart';
import 'recorder_command_gate.dart';

class ShellRecorderStore extends RecorderStore {
  ShellRecorderStore({
    required this.host,
    required this.names,
    required this.controlAllowed,
    required this.shareAllowed,
    required this.automaticContext,
  });
  final bool Function() controlAllowed;

  /// Whether the limits of this device let its user choose who joins.
  final bool Function() shareAllowed;
  final Object? Function() automaticContext;
  @override
  Object? get automaticOwner =>
      !_disposed && canOperate ? automaticContext() : null;
  @override
  String? get recorderComputer => switch (host) {
    RemoteHost(name: '') => 'the recorder computer',
    RemoteHost(:final name) => name,
    _ => null,
  };
  int _playbackEpoch = 0;
  @override
  int get playbackEpoch => _playbackEpoch;
  @override
  bool get canOperate => controlAllowed();
  bool? _lastCanOperate;
  final HostTransport? host;
  final Map<int, String> Function() names;
  @override
  Map<int, String> get channelNames {
    final inputs = Map<int, String>.of(names());
    final reported = _state['mixer_input_names'];
    if (reported is Map) {
      for (final entry in reported.entries) {
        final id = int.tryParse('${entry.key}');
        if (id != null &&
            inputs.containsKey(id) &&
            entry.value is String &&
            (entry.value as String).trim().isNotEmpty) {
          inputs[id] = entry.value as String;
        }
      }
    }
    return inputs;
  }

  bool _connected = false,
      _pending = false,
      _stateRefreshing = false,
      _disposed = false;
  Future<bool>? _refreshing;
  int _stateGeneration = 0;
  final _progressAge = Stopwatch();
  final _startAge = Stopwatch();
  bool _startIsSlow = false;
  @override
  bool get startIsSlow => _startIsSlow;
  String? _error;
  String? _recordingAccessHint;
  @override
  String? get recordingAccessHint => _recordingAccessHint;
  Map<String, dynamic> _state = {};
  List<Map<String, dynamic>> _devices = [], _takes = [], _takesAway = [];
  DateTime _lastRefresh = DateTime.fromMillisecondsSinceEpoch(0);
  late final RecorderCommandGate _gate = RecorderCommandGate(_notify);
  bool _uncertain = false;
  bool _transferring = false;
  bool _uncertainAutomatic = false;
  Object? _takesRevision;
  bool _takesDue = true;
  Completer<void>? _verification;
  bool _observedUncertainPending = false;
  final _random = Random.secure();
  @override
  bool get connected => _connected;
  @override
  bool get pending =>
      _pending ||
      _gate.pending ||
      _uncertain ||
      _state['soundcheck_pending'] == true ||
      _state['monitor_pending'] == true;
  @override
  String? get error => _error;
  @override
  Map<String, dynamic> get state => _state;
  final _live = ValueNotifier(0);
  @override
  Listenable get live => _live;

  /// What moves by itself while audio runs, here and in `monitor`.
  static const _moving = {
    'live_peaks',
    'recorded_frames',
    'position_frames',
    'recording_clock',
    'peak_left',
    'peak_right',
    'peak',
    'queue_frames',
    'drift_ppm',
    'done_bytes',
  };

  /// Whether two states differ in nothing but the values that move. The number
  /// of levels counts: it is the number of inputs.
  static bool _onlyMoved(Object? a, Object? b) {
    if (a is Map && b is Map) {
      return a.length == b.length &&
          a.entries.every(
            (entry) =>
                b.containsKey(entry.key) &&
                (_moving.contains(entry.key)
                    ? _count(entry.value) == _count(b[entry.key])
                    : _onlyMoved(entry.value, b[entry.key])),
          );
    }
    if (a is List && b is List) {
      return a.length == b.length &&
          a.indexed.every((item) => _onlyMoved(item.$2, b[item.$1]));
    }
    return a == b;
  }

  static int? _count(Object? value) => value is List ? value.length : null;

  @override
  List<Map<String, dynamic>> get devices => _devices;
  @override
  List<Map<String, dynamic>> get takes => _takes;
  @override
  List<Map<String, dynamic>> get takesAway => _takesAway;
  void _notify() {
    if (!_disposed) notifyListeners();
  }

  Future<Map<String, dynamic>> _request(String path,
      {Map<String, dynamic>? body,
      Duration timeout = const Duration(seconds: 4)}) async {
    final currentHost = host;
    if (currentHost == null) throw StateError('Recorder unavailable');
    return currentHost.recorderRequest(path, body: body, timeout: timeout);
  }

  @override
  bool get canAdminRemote => !kIsWeb && host is DesktopHost;
  @override
  bool get canShareMixer => canAdminRemote && shareAllowed();
  @override
  Map<String, dynamic> get remoteStatus => _remoteStatus;
  @override
  List<String> get remoteClients => _remoteClients;
  @override
  RemoteAccessView? get remoteAccess => _remoteAccess;
  @override
  String? get remoteError => _remoteError;
  @override
  bool get remotePending => _remotePending;
  Map<String, dynamic> _remoteStatus = {};
  List<String> _remoteClients = [];
  RemoteAccessView? _remoteAccess;
  int _remoteMutation = 0;
  String? _remoteError;
  String _accessError(Object error) {
    if (error is HostRequestException) return plainError(error.message);
    if (error is TimeoutException) return 'The recorder computer did not respond. Try again.';
    if (error is SocketException) return 'Cannot reach the recorder computer.';
    if (error is StateError) return plainError(error);
    if (error is ArgumentError) return plainError(error);
    return 'Could not update access settings. Try again.';
  }
  bool _remotePending = false, _remoteRefreshing = false;
  DateTime _remoteLastRefresh = DateTime.fromMillisecondsSinceEpoch(0);

  Future<String?> _microphonePermission({bool request = false}) async {
    if (kIsWeb || !Platform.isMacOS || host is! DesktopHost) return null;
    final status = await const MethodChannel('openfader/audio_permission')
        .invokeMethod<String>(
            request ? 'requestMicrophone' : 'microphoneStatus');
    _recordingAccessHint = switch (status) {
      'authorized' || 'notDetermined' => null,
      'pending' => 'Allow the microphone in the macOS window, then try again.',
      'denied' =>
        'Allow the microphone in System Settings, Privacy & Security.',
      'restricted' => 'macOS restricts microphone access. Contact your administrator.',
      _ => 'Could not verify microphone access. Check System Settings.',
    };
    await (host as DesktopHost).remoteAdminRequest('microphone',
        body: {'authorized': status == 'authorized'});
    return status;
  }

  Future<void> _refreshRemote({bool permissionOnly = false}) async {
    if (!canAdminRemote || _remoteRefreshing || _remotePending || _disposed) {
      return;
    }
    final mutation = _remoteMutation;
    _remoteRefreshing = true;
    _remoteLastRefresh = steadyNow();
    try {
      await _microphonePermission();
      if (permissionOnly || _disposed) return;
      final desktop = host as DesktopHost;
      final status = await desktop.remoteAdminRequest('status');
      final clients = await desktop.remoteAdminRequest('clients');
      if (_disposed || mutation != _remoteMutation) return;
      _remoteStatus = status;
      _remoteClients = (clients['clients'] is List)
          ? (clients['clients'] as List).whereType<String>().toList()
          : [];
      _remoteAccess = RemoteAccessView.read(clients);
    } catch (e) {
      if (_disposed || mutation != _remoteMutation) return;
      _remoteAccess = null;
      _remoteError = _accessError(e);
    } finally {
      _remoteRefreshing = false;
      if (!permissionOnly) _notify();
    }
  }

  /// How many other devices use the mixer through this computer now.
  Future<int> devicesHere() async {
    if (!canAdminRemote) return 0;
    try {
      final view = RemoteAccessView.read(
          await (host as DesktopHost).remoteAdminRequest('clients'));
      return view?.clients
              .where((client) => client.connections > 0 && !client.waiting)
              .length ??
          0;
    } catch (error) {
      // Without an answer the user can still quit.
      debugPrint('Could not read the connected devices: $error');
      return 0;
    }
  }

  @override
  Future<void> setRemoteAccess(RemoteAccessEdit edit) async {
    if (_disposed || !canShareMixer || _remotePending) return;
    if (!edit.current(_remoteAccess)) {
      _remoteError = 'Device access changed. Reopen the editor.';
      _notify();
      return;
    }
    _remoteMutation++;
    _remotePending = true;
    _remoteError = null;
    _notify();
    try {
      final response = await (host as DesktopHost).remoteAdminRequest(
        'access',
        body: edit.body,
      );
      if (_disposed) return;
      final view = RemoteAccessView.read(response);
      if (!edit.applied(view)) {
        throw const FormatException('Unconfirmed client access');
      }
      _remoteAccess = view;
      _remoteClients = [for (final client in view!.clients) client.id];
    } catch (_) {
      _remoteAccess = null;
      _remoteError =
          'That was not confirmed. Check the device list.';
    } finally {
      _remotePending = false;
      _notify();
      if (_remoteAccess == null) await _refreshRemote();
    }
  }

  @override
  Future<void> remoteAction(String action, [String? value]) async {
    if (_disposed || !canAdminRemote || _remotePending || action == 'access') {
      return;
    }
    if (action != 'allowRecording' && !canShareMixer) return;
    _remoteMutation++;
    _remotePending = true;
    _remoteError = null;
    _notify();
    try {
      if (action == 'allowRecording') {
        if (kIsWeb || !Platform.isMacOS) {
          throw StateError(
              'Allow the microphone in the settings of this device.');
        }
        await _microphonePermission(request: true);
        return;
      }
      final Map<String, dynamic> body;
      switch (action) {
        case 'enable':
          body = {'ip': '0.0.0.0'};
        case 'web_enable':
          body = {};
        case 'password':
          body = {'password': value ?? ''};
        case 'revoke':
          body = {'client_id': value};
        default:
          body = {};
      }
      await (host as DesktopHost).remoteAdminRequest(action, body: body);
    } catch (e) {
      _remoteError = _accessError(e);
    } finally {
      _remotePending = false;
      _notify();
      await _refreshRemote();
    }
  }

  bool _meterWanted = false;
  DateTime _meterSentAt = DateTime.fromMillisecondsSinceEpoch(0);

  /// The host holds the meter for 10 s per request; renew well inside that.
  static const _meterRenewal = Duration(seconds: 3);

  @override
  void setInputMeter(bool wanted) {
    if (wanted == _meterWanted || _disposed) return;
    _meterWanted = wanted;
    _meterSentAt = DateTime.fromMillisecondsSinceEpoch(0);
    unawaited(_sendInputMeter(wanted));
  }

  Future<void> _sendInputMeter(bool enabled) async {
    _meterSentAt = steadyNow();
    final id = List.generate(
            16, (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'))
        .join();
    try {
      await _request('command', body: {
        'request_id': id,
        'action': 'input_meter',
        'args': {'enabled': enabled},
      });
    } catch (e) {
      // Levels are optional; the inputs stay usable without them.
      debugPrint('Recorder input meter request failed: $e');
    }
  }

  bool _workspaceOpen = false;
  bool _deviceScanDue = true;
  String? _deviceHost;

  /// Since the recorder last gave no answer. Stopped while it does.
  final _unheard = Stopwatch();
  static const _firstPause = Duration(milliseconds: 500);
  static const _longPause = Duration(seconds: 2);
  Duration _pause = _firstPause;

  /// A recorder that is away is asked again after a pause, not on every tick.
  bool get _rests => _unheard.isRunning && _unheard.elapsed < _pause;

  void _noteState({required bool heard}) {
    if (heard) {
      _unheard.stop();
      _pause = _firstPause;
      return;
    }
    if (_unheard.isRunning) {
      _pause *= 2;
      if (_pause > _longPause) _pause = _longPause;
    }
    _unheard
      ..reset()
      ..start();
  }

  void tick({required bool workspaceOpen}) {
    final allowed = canOperate;
    if (_lastCanOperate != allowed) {
      if (_lastCanOperate != null) _playbackEpoch++;
      _lastCanOperate = allowed;
      _notify();
    }
    if (!_startIsSlow && _startAge.elapsed >= const Duration(seconds: 5)) {
      _startIsSlow = true;
      _notify();
    }
    if (workspaceOpen && !_workspaceOpen) {
      // Make a full refresh due even if a status request is still in flight.
      _lastRefresh = _remoteLastRefresh = DateTime.fromMillisecondsSinceEpoch(0);
      _takesDue = true;
    }
    _workspaceOpen = workspaceOpen;
    final now = steadyNow();
    // Paired clients depend on the host's current macOS microphone grant
    // even while the desktop operator is on another page.
    if (canAdminRemote &&
        (workspaceOpen || Platform.isMacOS) &&
        now.difference(_remoteLastRefresh) >= const Duration(seconds: 2)) {
      unawaited(_refreshRemote(permissionOnly: !workspaceOpen));
    }
    if (_meterWanted && now.difference(_meterSentAt) >= _meterRenewal) {
      unawaited(_sendInputMeter(true));
    }
    final copying = workspaceOpen &&
        (_transferring || (canAdminRemote && _state['transfer'] != null));
    final verifying = (_state['soundcheck_pending'] == true || copying) &&
        (!_progressAge.isRunning || _progressAge.elapsedMilliseconds >= 400);
    final active = _meterWanted ||
        _state['transport'] == 'recording' ||
        _state['transport'] == 'playing' ||
        (_state['monitor'] is Map &&
            (_state['monitor'] as Map)['active'] == true);
    // Outside Recorder only the tray and transport/recovery banner consume
    // state. Keep those responsive without streaming live levels every tick.
    final interval = active && !workspaceOpen
        ? const Duration(milliseconds: 500)
        : const Duration(seconds: 2);
    if (_stateRefreshing || _rests) return;
    if (_refreshing == null && now.difference(_lastRefresh) >= interval) {
      unawaited(refresh());
    } else if ((active && workspaceOpen) || verifying) {
      if (verifying) {
        _progressAge
          ..reset()
          ..start();
      }
      // A slow take list must not stall transport and level updates.
      unawaited(_refreshLiveState());
    }
  }

  Future<void> _refreshLiveState() async {
    _stateRefreshing = true;
    final version = _stateGeneration;
    try {
      final result = await _request('state');
      _noteState(heard: true);
      if (!_disposed && version == _stateGeneration) {
        // State is a full transport snapshot. Only device-scan metadata is
        // sourced separately. Discard old signal and helper diagnostics.
        final next = {
          'device_scan_pending': _state['device_scan_pending'],
          'device_scan_error': _state['device_scan_error'],
          ...result,
        };
        final quiet = _connected && _onlyMoved(_state, next);
        _state = next;
        _followLoop();
        _connected = true;
        quiet ? _live.value++ : _notify();
      }
    } catch (_) {
      // The regular refresh reports connection errors and retries.
      _noteState(heard: false);
    } finally {
      _stateRefreshing = false;
    }
  }

  @override
  Future<bool> refresh() {
    if (_disposed) return Future.value(false);
    return _refreshing ??= _readSnapshot().whenComplete(() => _refreshing = null);
  }

  /// Commands that leave every take as it is.
  static const _playsOnly = {
    'play',
    'pause',
    'seek',
    'set_loop',
    'set_track_mix',
  };

  String? _heardLoop;

  /// Another device may have marked the part that repeats now.
  void _followLoop() {
    final id = _state['selected_take_id'], loop = _state['loop_range'];
    if (_state['input_mode'] != 'soundcheck') {
      _heardLoop = null;
      return;
    }
    // One of this device is under way, and is newer than what is told here.
    if (pending || id is! String || loop is! Map) return;
    final start = loop['start_frame'], end = loop['end_frame'];
    final on = loop['enabled'] == true;
    final heard = '$id $start $end $on';
    if (heard == _heardLoop) return;
    _heardLoop = heard;
    if (on && start is num && end is num) {
      ranges[id] = (start.toInt(), end.toInt());
      rangesOff.remove(id);
    } else if (!on && ranges.containsKey(id)) {
      rangesOff.add(id);
    }
  }

  bool _allWanted = false;

  /// Reads the takes and the interfaces too, which otherwise only the open page
  /// needs.
  Future<bool> readAll() async {
    _allWanted = true;
    try {
      return await _freshSnapshot();
    } finally {
      _allWanted = false;
    }
  }

  // A snapshot started before selection, a command response or a device scan
  // cannot establish that operation's outcome.
  Future<bool> _freshSnapshot({bool takes = true}) async {
    final earlier = _refreshing;
    if (earlier != null) await earlier;
    if (takes) _takesDue = true;
    return refresh();
  }

  Future<bool> _readSnapshot() async {
    _stateGeneration++;
    // The recorder answers in order. What it says after a command that got no
    // answer in time is the outcome of that command.
    final overdue = _uncertain && !_uncertainAutomatic;
    _lastRefresh = steadyNow();
    Future<(Map<String, dynamic>?, String?)> read(String path) async {
      try {
        final result = await _request(path);
        // State diagnostics describe capture/playback failures on a reachable
        // host. Keep that state visible and Stop/Recover available.
        if (path != 'state' && result['error'] != null) {
          throw StateError('${result['error']}');
        }
        return (result, null);
      } catch (e) {
        debugPrint('Recorder $path refresh failed: $e');
        return (null,
            recorderGone(this));
      }
    }

    try {
      // The devices endpoint also starts and drains the saved-interface
      // restore scan. Finish that handshake even if Recorder never opens.
      final instance =
          host is DesktopHost ? (host as DesktopHost).instanceId : null;
      final details = _workspaceOpen || _allWanted;
      final asked = details && _takesDue;
      final results = await Future.wait([
        read('state'),
        if (details || _deviceScanDue || instance != _deviceHost)
          read('devices'),
        if (asked) read('takes'),
      ]);
      if (_disposed) return false;
      final state = results[0].$1;
      _connected = state != null;
      _noteState(heard: _connected);
      if (state != null) {
        _state = state;
        _followLoop();
        final place = state['transfer_directory'];
        if (!_leftoversCleared && canAdminRemote && place is String) {
          _leftoversCleared = true;
          if (!_transferring && state['transfer'] == null) {
            unawaited(_clearLeftovers(place));
          }
        }
        if (_uncertain && state['soundcheck_pending'] == true) {
          _observedUncertainPending = true;
        } else if (_uncertain &&
            _observedUncertainPending &&
            state['soundcheck_pending'] == false) {
          _uncertain = false;
          _uncertainAutomatic = false;
          _observedUncertainPending = false;
        } else if (overdue &&
            state['soundcheck_pending'] != true &&
            state['monitor_pending'] != true) {
          _uncertain = false;
        }
      }
      final deviceResult = results.elementAtOrNull(1)?.$1;
      if (deviceResult != null) {
        _deviceHost = instance;
        _deviceScanDue = deviceResult['scan_pending'] == true;
        _devices = _list(deviceResult['devices']);
        _state = {
          ..._state,
          'device_scan_pending': deviceResult['scan_pending'],
          'device_scan_error': deviceResult['scan_error']
        };
      }
      // The list of takes is long, so it is asked for again only when it
      // changed. A recorder computer of an older version does not tell that.
      final revision = state?['takes_revision'];
      final listed = asked
          ? results.last
          : details &&
                state != null &&
                (revision == null || revision != _takesRevision)
          ? await read('takes')
          : null;
      if (_disposed) return false;
      final takes = listed?.$1;
      if (takes != null) {
        _takesDue = false;
        _takesRevision = takes['revision'];
        _takes = _takeList(takes['takes']);
        _takesAway = _takeList(takes['away']);
      }
      final failures =
          [...results, ?listed].map((result) => result.$2).whereType<String>().toList();
      if (_error == null || _error!.startsWith('Recorder:')) {
        _error =
            failures.isEmpty ? null : 'Recorder: ${failures.first}';
      }
      return failures.isEmpty &&
          state?['available'] == true &&
          (deviceResult == null || deviceResult['devices'] is List) &&
          (takes == null || takes['takes'] is List);
    } finally {
      _notify();
    }
  }

  List<Map<String, dynamic>> _takeList(dynamic value) =>
      _list(value).map((take) {
        final manifest = take['manifest'];
        return manifest is Map
            ? {
                ...take,
                'name': manifest['name'] ?? take['name'],
                'duration_frames': manifest['frames'],
                'sample_rate': manifest['sample_rate'],
                'complete': manifest['complete']
              }
            : take;
      }).toList();
  List<Map<String, dynamic>> _list(dynamic value) => value is List
      ? value.whereType<Map>().map((e) => Map<String, dynamic>.from(e)).toList()
      : [];
  @override
  Future<void> command(String action, [Map<String, dynamic> args = const {}]) {
    if ((pending && action != 'stop') || _disposed) return Future.value();
    final automatic = action == 'enter_soundcheck';
    final owner = automatic ? automaticOwner : null;
    final epoch = ++_playbackEpoch;
    final starting = action == 'start_recording';
    return _gate.run(action, () async {
      if (_disposed) {
        return;
      }
      _error = null;
      _notify();
      final id = _requestId();
      final verification = automatic ? Completer<void>() : null;
      final stopping = action == 'stop' && _state['soundcheck_pending'] == true
          ? _verification
          : null;
      var stopped = false;
      try {
        if (!kIsWeb &&
            starting &&
            host?.supportsAdministration == true &&
            Platform.isMacOS) {
          final status = await _microphonePermission(request: true);
          if (status != 'authorized') {
            if (_recordingAccessHint == null) {
              _error = 'Microphone access is not confirmed. Tap Record again.';
            }
            // A pending system prompt never starts a recording on its own.
            return;
          }
          // Cancelled while the system asked.
          if (epoch != _playbackEpoch) return;
        }
        if (starting) _startAge.start();
        // Includes Stop and callbacks returning from a previously opened
        // dialog. Recorder commands use HTTP rather than the mixer socket.
        if (!canOperate) {
          throw StateError(recorderViewOnly);
        }
        if (automatic &&
            (owner == null || owner != automaticOwner || epoch != _playbackEpoch)) {
          throw StateError('Your access changed. Try again.');
        }
        // Only the original automatic take can need a full PCM read. The
        // helper enforces a 30-minute ceiling plus setup and cleanup time.
        if (verification != null) _verification = verification;
        final response = _request(
          'command',
          body: {'request_id': id, 'action': action, 'args': args},
          timeout: automatic
              ? const Duration(minutes: 32)
              : const Duration(seconds: 60),
        );
        // A positively acknowledged Stop for this observed verification
        // releases the gate even if the long request's response was lost.
        final result = verification == null
            ? await response
            : await Future.any<Map<String, dynamic>?>([
                response,
                verification.future.then((_) => null),
              ]);
        if (result == null) return;
        if (automatic &&
            result['request_id'] == id &&
            result['error'] == 'Verification cancelled') {
          return;
        }
        // Cancelled here, so it is no news.
        if (starting &&
            epoch != _playbackEpoch &&
            result['request_id'] == id &&
            result['error'] == 'capture cancelled') {
          return;
        }
        if (result['request_id'] != id || result['ok'] != true) {
          throw StateError(
              '${result['error'] ?? 'Command was not acknowledged'}');
        }
        stopped = action == 'stop';
      } on TimeoutException catch (e) {
        _uncertain = true;
        if (automatic) {
          _uncertainAutomatic = true;
          _observedUncertainPending = _state['soundcheck_pending'] == true;
        }
        debugPrint('Recorder command $action timed out: $e');
        _error = automatic
            ? 'Playback is not confirmed. Tap Stop and check the mixer.'
            : 'The recorder took too long. Check what it shows, then try again.';
      } catch (e) {
        // Permission and command validation failures do not disconnect a
        // reachable host. The refresh below still detects a lost transport.
        if (e is IOException) _connected = false;
        debugPrint('Recorder command $action failed: $e');
        _error = e is IOException
            ? recorderComputer == null
                ? 'The recorder does not answer. Try again.'
                : 'The connection to the recorder computer was lost. Try again.'
            : recorderError(e, action);
      } finally {
        if (starting) {
          _startAge
            ..stop()
            ..reset();
          _startIsSlow = false;
        }
        if (verification != null && identical(verification, _verification)) {
          _verification = null;
        }
        _notify();
        // The list is read from the disk of the recorder.
        await _freshSnapshot(takes: !_playsOnly.contains(action));
        if (stopped &&
            connected &&
            _state['soundcheck_pending'] == false &&
            _state['transport'] == 'stopped') {
          if (stopping != null &&
              identical(stopping, _verification) &&
              !stopping.isCompleted) {
            stopping.complete();
          }
          if (_uncertainAutomatic) {
            _uncertain = false;
            _uncertainAutomatic = false;
            _observedUncertainPending = false;
          }
        }
      }
    });
  }

  @override
  String? get transferNote => _transferNote;
  String? _transferNote;

  @override
  Future<String?> transferTake(String action, Map<String, dynamic> args) async {
    if (pending || _transferring || _disposed) {
      return recorderWaits;
    }
    if (!canOperate) return recorderViewOnly;
    String? instance() =>
        host is DesktopHost ? (host as DesktopHost).instanceId : null;
    final begun = instance();
    final id = _requestId();
    _transferring = true;
    _transferNote = null;
    _notify();
    var unheard = 0;
    try {
      while (true) {
        try {
          final result = await _request(
            'command',
            body: {'request_id': id, 'action': action, 'args': args},
            timeout: const Duration(seconds: 60),
          );
          if (result['request_id'] != id || result['ok'] != true) {
            throw StateError(
                '${result['error'] ?? 'Command was not acknowledged'}');
          }
          final note = result['note'];
          if (note is String && note.trim().isNotEmpty) {
            _transferNote = note.trim();
          }
          return null;
        } on TimeoutException {
          // Asks for the same transfer again. The recorder knows it by its
          // request ID, so this cannot copy a take twice.
          if (_disposed || begun == null || instance() != begun) rethrow;
          // A long take goes on for as long as the recorder says that it does.
          await _freshSnapshot(takes: false);
          final running = _state['transfer'];
          if (_connected &&
              running is Map &&
              running['take_id'] == args['take_id']) {
            unheard = 0;
          } else if (_disposed || ++unheard >= 3) {
            rethrow;
          }
        }
      }
    } catch (e) {
      debugPrint('Recorder command $action failed: $e');
      return switch (e) {
        TimeoutException() => recorderSlow,
        IOException() => recorderLost,
        _ => recorderError(e, action),
      };
    } finally {
      _transferring = false;
      _notify();
      await _freshSnapshot();
    }
  }

  @override
  Future<bool> cancelTransfer() async {
    if (!canOperate || _disposed) return false;
    try {
      final result = await _request(
        'command',
        body: {
          'request_id': _requestId(),
          'action': 'cancel_transfer',
          'args': const <String, dynamic>{},
        },
      );
      return result['ok'] == true;
    } catch (e) {
      debugPrint('Transfer could not be cancelled: $e');
      return false;
    }
  }

  static bool _leftoversCleared = false;

  /// Removes what an import or export left when the program was ended in the
  /// middle of it. Once after a start, before one can begin, and only names
  /// that this app gives.
  Future<void> _clearLeftovers(String place) async {
    final ours = RegExp(r'^transfer-[0-9a-f]{32}$');
    RandomAccessFile? alone;
    try {
      final folder = Directory(place);
      if (await FileSystemEntity.type(place, followLinks: false) !=
          FileSystemEntityType.directory) {
        return;
      }
      alone = await holdTransfers(
          await folder.resolveSymbolicLinks(), alone: true);
      if (alone == null) return;
      await for (final left in folder.list(followLinks: false)) {
        if (left is Link ||
            !ours.hasMatch(left.uri.pathSegments.lastWhere(
                (part) => part.isNotEmpty,
                orElse: () => ''))) {
          continue;
        }
        await left.delete(recursive: true);
      }
    } on FileSystemException catch (e) {
      debugPrint('Transfer files remain in $place: $e');
    } finally {
      await alone?.close();
    }
  }

  String _requestId() => List.generate(
          16, (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'))
      .join();

  /// The marks of the takes that were shown, for the revision that was asked
  /// for and the one that came, and how often that failed.
  final Map<
    String,
    ({List<RecorderMarker> list, Object? asked, Object? revision, int failed})
  > _markers = {};
  final _readingMarkers = <String, Future<void>>{};
  final _changedMarkers = <String>{};

  /// Each damage of the marker files that was told, and one that was not yet.
  final _damageSeen = <String>{};
  bool _tellDamage = false;

  @override
  String? takeMarkerNotice() {
    if (!_tellDamage) return null;
    _tellDamage = false;
    return 'Some markers could not be read. New markers work.';
  }

  @override
  List<RecorderMarker> markersOf(String? takeId) =>
      hasMarkers ? _markers[takeId]?.list ?? const [] : const [];

  bool _markersStale(String takeId) {
    final revisions = _state['markers'];
    final revision = revisions is Map ? revisions[takeId] : null;
    if (revision == null) return false;
    final known = _markers[takeId];
    return known == null ||
        revision != known.asked && revision != known.revision ||
        known.failed > 0 && known.failed < 3;
  }

  @override
  Future<void> readMarkers(String takeId) {
    if (_disposed ||
        !_connected ||
        !_markersStale(takeId) && !_changedMarkers.contains(takeId)) {
      return Future.value();
    }
    // One that runs reads again for a change that came meanwhile.
    return _readingMarkers[takeId] ??=
        _readMarkers(takeId).whenComplete(() {
      _readingMarkers.remove(takeId);
    });
  }

  Future<void> _readMarkers(String takeId) async {
    Object? asked;
    var wanted = false;
    try {
      do {
        wanted = _changedMarkers.remove(takeId);
        asked = (_state['markers'] as Map?)?[takeId];
        final result = await _request('command', body: {
          'request_id': _requestId(),
          'action': 'list_markers',
          'args': {'take_id': takeId},
        });
        if (_disposed) return;
        if (result['ok'] != true || result['markers'] is! List) {
          throw StateError('${result['error']}');
        }
        if (result['damage'] case final List damage) {
          for (final name in damage.whereType<String>()) {
            if (_damageSeen.add(name)) _tellDamage = true;
          }
        }
        _markers[takeId] = (
          list: [
            for (final marker in _list(result['markers']))
              if ((marker['id'], marker['frame'])
                  case (final String id, final num frame))
                RecorderMarker(
                  id: id,
                  frame: frame.toInt(),
                  label: '${marker['label'] ?? ''}'.trim(),
                ),
          ],
          asked: asked,
          revision: result['revision'],
          failed: 0,
        );
        _notify();
      } while (_changedMarkers.contains(takeId) || _markersStale(takeId));
    } catch (e) {
      debugPrint('Recorder markers could not be read: $e');
      final known = _markers[takeId];
      _markers[takeId] = (
        list: known?.list ?? const [],
        asked: asked,
        revision: known?.revision,
        failed: asked == known?.asked ? (known?.failed ?? 0) + 1 : 1,
      );
      // Not read, so the change is still to be shown.
      if (wanted) _changedMarkers.add(takeId);
    }
  }

  @override
  Future<String?> changeMarkers(String action, Map<String, dynamic> args,
      {RecorderMarkerUndo? undoes}) async {
    if (!canOperate || _disposed) return recorderViewOnly;
    final takeId = '${args['take_id']}';
    if (undoes != null) {
      _changedMarkers.add(takeId);
      await readMarkers(takeId);
      if (_disposed) return null;
      if (_changedMarkers.contains(takeId)) return recorderLost;
    }
    final before =
        markersOf(takeId).where((marker) => marker.id == args['id']).firstOrNull;
    if (undoes != null &&
        before != null &&
        (before.label != (undoes.name ?? before.label) ||
            before.frame != (undoes.frame ?? before.frame))) {
      return 'This marker was changed again on another device.';
    }
    try {
      final result = await _request('command', body: {
        'request_id': _requestId(),
        'action': action,
        'args': args,
      });
      if (result['ok'] != true) throw StateError('${result['error']}');
      if (undoes == null) _keepUndo(action, args, result['id'], before);
    } catch (e) {
      debugPrint('Recorder command $action failed: $e');
      if (e is TimeoutException || e is IOException) {
        // It may have been done all the same.
        _changedMarkers.add(takeId);
        unawaited(readMarkers(takeId));
        return e is IOException ? recorderLost : recorderSlow;
      }
      return recorderError(e, action);
    }
    // A stopped recorder tells its state only now and then.
    _changedMarkers.add(takeId);
    await readMarkers(takeId);
    return null;
  }

  void _keepUndo(String action, Map<String, dynamic> done, Object? id,
      RecorderMarker? before) {
    final takeId = '${done['take_id']}';
    final (label, back, args) = switch (action) {
      'annotate' => ('Undo add marker', 'delete_marker', const {}),
      'delete_marker' => ('Undo delete marker', 'restore_marker', const {}),
      'rename_marker' when before != null => (
          'Undo rename marker',
          action,
          {'label': before.label}
        ),
      'move_marker' when before != null => (
          'Undo move marker',
          action,
          {'frame': before.frame}
        ),
      _ => ('', '', const {}),
    };
    if (back.isEmpty || id is! String) return;
    undo.add(RecorderMarkerUndo(takeId, label,
        action: back,
        args: {'take_id': takeId, 'id': id, ...args},
        name: done['label'] is String ? '${done['label']}'.trim() : null,
        frame: done['frame'] is int ? done['frame'] as int : null));
  }

  /// Enough for two views of the widest window.
  static const _waveformsKept = 24;
  final Map<String, Map<String, dynamic>> _waveformCache = {};
  @override
  Future<Map<String, dynamic>> waveform(
      String takeId, int start, int end, int buckets) async {
    final key = '$takeId:$start:$end:$buckets';
    final cached = _waveformCache[key];
    if (cached != null) return cached;
    final result = await _request('waveform', body: {
      'take_id': takeId,
      'start_frame': start,
      'end_frame': end,
      'buckets': buckets,
      'packed': true
    });
    if (result['error'] != null) throw StateError('${result['error']}');
    if (_waveformCache.length >= _waveformsKept) {
      _waveformCache.remove(_waveformCache.keys.first);
    }
    // A live interval can gain more published PCM bins on the next shell poll.
    result['channels'] = _peaks(result['channels']);
    if (result['complete'] != false) _waveformCache[key] = result;
    return result;
  }

  /// The lowest and highest of each step in turn, one list for each channel. A
  /// recorder computer of an older version sends them as numbers.
  static List<Float32List> _peaks(Object? channels) => [
        if (channels is List)
          for (final channel in channels)
            if (channel is String)
              _unpack(base64Decode(channel))
            else if (channel is List)
              Float32List.fromList([
                for (final pair in channel)
                  if (pair is List && pair.length == 2)
                    for (final value in pair)
                      value is num ? value.toDouble() : 0,
              ])
            else
              Float32List(0),
      ];

  static Float32List _unpack(Uint8List bytes) {
    final data = ByteData.sublistView(bytes);
    final peaks = Float32List(bytes.length ~/ 4 * 2);
    for (var i = 0; i < peaks.length; i++) {
      peaks[i] = data.getInt16(i * 2, Endian.little) / 32767;
    }
    return peaks;
  }

  @override
  Future<bool> refreshDevices() async {
    if (pending || _disposed || !canOperate) return false;
    final epoch = _playbackEpoch;
    bool current() => !_disposed && canOperate && _playbackEpoch == epoch;
    _pending = true;
    _error = null;
    _notify();
    try {
      // Refresh starts an asynchronous host scan. Its immediate reply still
      // contains the previous device list. Only use a completed, current scan.
      var scan = await _request('devices/refresh', body: {});
      final age = Stopwatch()..start();
      while (scan['scan_pending'] == true && current()) {
        if (age.elapsed >= const Duration(seconds: 12)) {
          throw TimeoutException('Audio interface scan timed out');
        }
        await Future<void>.delayed(const Duration(milliseconds: 160));
        if (!current()) return false;
        scan = await _request('devices');
      }
      if (!current()) return false;
      if (scan['scan_pending'] != false ||
          scan['scan_error'] != null ||
          scan['error'] != null) {
        throw StateError('${scan['scan_error'] ?? 'Audio scan unavailable'}');
      }
      return await _freshSnapshot() &&
          current() &&
          _state['device_scan_pending'] == false &&
          _state['device_scan_error'] == null;
    } catch (e) {
      if (current()) _error = recorderReason(e);
      return false;
    } finally {
      _pending = false;
      _notify();
    }
  }

  @override
  Future<bool> quitHost() async {
    if (host == null || _pending) return false;
    _pending = true;
    _error = null;
    _notify();
    try {
      await host!.quitHost();
      return true;
    } catch (e) {
      _error = failed('Could not quit OpenFader.', e);
      return false;
    } finally {
      _pending = false;
      _notify();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    copy.dispose();
    _live.dispose();
    super.dispose();
  }
}
