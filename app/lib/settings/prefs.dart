// Typed app preferences over SharedPreferences. One instance lives for the
// app session (`PrefsService.instance`); UI reads it directly and listens
// for the knobs that need live apply.
library;

import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import '../mixer/store.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:wakelock_plus/wakelock_plus.dart';

import '../core/access_policy.dart';
import '../core/audio_spectrum_peaks.dart';
import '../core/talkback_gesture.dart';
import '../core/monitor_group.dart';
import '../mixer/mixer_layers.dart';
import '../mixer/strip_layout.dart';
import '../mixer/surface_layout.dart';
import 'channel_icons.dart';
import 'mixer_scopes.dart';

class PrefsService extends ChangeNotifier {
  PrefsService._();
  static final PrefsService instance = PrefsService._();
  static Future<void>? _initializing;

  SharedPreferences? _prefs;
  ChannelIconRepository? channelIcons;
  MixerScopes? _scopes;
  bool get loaded => _prefs != null;

  static Future<void> ensureInitialized() => _initializing ??= _initialize();
  static Future<void> _initialize() async {
    try {
      instance._prefs = await SharedPreferences.getInstance();
      instance._scopes = MixerScopes(instance._prefs!);
      instance.channelIcons = ChannelIconRepository(instance._prefs!);
      await instance.channelIcons!.initialize();
    } catch (_) {
      _initializing = null;
      rethrow;
    }
    instance._accessPolicy = null;
    instance._accessRevision++;
    instance._applyWakeLock();
    instance.notifyListeners();
  }

  static const _accessKey = 'openfader.accessPolicy.v2';
  AccessPolicy? _accessPolicy;
  bool _accessSaving = false;
  int _accessRevision = 0;
  bool get accessSaving => _accessSaving;
  int get accessRevision => _accessRevision;

  /// Read a committed snapshot, never SharedPreferences' optimistic cache.
  AccessPolicy get accessPolicy => _accessPolicy ??= AccessPolicy.decode(
        _prefs?.getString(_accessKey),
        _prefs?.getString('openfader.accessLimits.v1'),
      );
  Set<String> get blockedAccess => accessPolicy.blocked;

  void requireAccessEditable() {
    if (accessSaving || accessPolicy.locked) {
      throw StateError('Unlock this device’s access limits first.');
    }
  }

  Future<void> _saveAccess(AccessPolicy next) async {
    if (_accessSaving) throw StateError('An access change is already saving.');
    _accessSaving = true;
    // Invalidate captures and queued work even when persistence later fails.
    _accessRevision++;
    notifyListeners();
    try {
      await _set(_accessKey, next.encode());
      _accessPolicy = next;
    } finally {
      _accessSaving = false;
      _accessRevision++;
      notifyListeners();
    }
  }

  Future<void> setBlockedAccess(Set<String> keys) async {
    await ensureInitialized();
    requireAccessEditable();
    await _saveAccess(accessPolicy.copyWith(blocked: keys));
  }

  Future<void> setAccessPasscode(String passcode, String confirmation) async {
    await ensureInitialized();
    requireAccessEditable();
    if (accessPolicy.hasPasscode) {
      throw StateError('Use Change passcode for an existing passcode.');
    }
    AccessPolicy.validatePasscode(passcode, confirmation);
    await _saveAccess(accessPolicy.copyWith(passcode: passcode, locked: true));
  }

  Future<void> lockAccess() async {
    await ensureInitialized();
    requireAccessEditable();
    if (!accessPolicy.hasPasscode) throw StateError('Set a passcode first.');
    await _saveAccess(accessPolicy.copyWith(locked: true));
  }

  Future<void> unlockAccess(String passcode) async {
    await ensureInitialized();
    accessPolicy.requirePasscode(passcode);
    await _saveAccess(accessPolicy.copyWith(locked: false));
  }

  Future<void> changeAccessPasscode(
    String current,
    String next,
    String confirmation,
  ) async {
    await ensureInitialized();
    requireAccessEditable();
    accessPolicy.requirePasscode(current);
    AccessPolicy.validatePasscode(next, confirmation);
    await _saveAccess(accessPolicy.copyWith(passcode: next));
  }

  Future<void> removeAccessPasscode(String current) async {
    await ensureInitialized();
    requireAccessEditable();
    accessPolicy.requirePasscode(current);
    await _saveAccess(accessPolicy.copyWith(passcode: ''));
  }

  /// Where layouts for this mixer are saved. The first call for a mixer
  /// copies what an earlier version saved under its network address.
  String mixerScope({
    required String driver,
    required String model,
    required String name,
    required String address,
  }) {
    final (scope, saving) = _scopes!.open(
        driver: driver, model: model, name: name, address: address);
    if (saving != null) {
      unawaited(saving.then((saved) {
        if (!saved) debugPrint('Saved layouts will be copied next time.');
        notifyListeners();
      }));
    }
    return scope;
  }

  // --- connection ----------------------------------------------------------
  bool get autoFind => _prefs?.getBool('openfader.autoFind') ?? true;
  bool get reconnectLast => _prefs?.getBool('openfader.reconnectLast') ?? true;

  /// False after an explicit disconnect until the next successful hardware
  /// connect. Keeps a cold start from re-dialling a desk the user just left.
  bool get reconnectArmed =>
      _prefs?.getBool('openfader.reconnectArmed') ?? true;
  String get startupDest =>
      _prefs?.getString('openfader.startupDest') ?? 'connections';
  String get lastMixerAddr =>
      _prefs?.getString('openfader.lastMixerAddr') ?? '';

  /// A local gesture preference, never a native mixer mode write.
  TalkbackModePreference get talkbackMode =>
      TalkbackModePreference.values.firstWhere(
        (mode) => mode.name == _prefs?.getString('openfader.talkbackMode'),
        orElse: () => TalkbackModePreference.momentary,
      );
  Future<void> setTalkbackMode(TalkbackModePreference mode) =>
      _set('openfader.talkbackMode', mode.name);

  // --- appearance -----------------------------------------------------------
  static const _appearances = ['dark', 'light', 'system'];
  static const _accents = ['lime', 'ocean', 'violet', 'amber'];
  String get appearance => _choice('openfader.appearance', _appearances, 'dark');
  String get accent => _choice('openfader.accent', _accents, 'lime');
  String _choice(String key, List<String> choices, String fallback) {
    final value = _prefs?.getString(key);
    return choices.contains(value) ? value! : fallback;
  }

  String get interfaceSize =>
      _prefs?.getString('openfader.interfaceSize') ?? 'comfortable';
  bool get keepAwake => _prefs?.getBool('openfader.keepAwake') ?? true;
  double get textScale => switch (interfaceSize) {
        'compact' => 0.9,
        'large' => 1.12,
        _ => 1.0,
      };

  // --- meters ----------------------------------------------------------------
  int get meterRate => _prefs?.getInt('openfader.meterRate') ?? 30;
  /// Seconds an analyzer peak stays, or [AudioSpectrumPeaks.untilReset].
  int get spectrumPeakHold {
    final stored = _prefs?.getInt('openfader.spectrumPeakHold');
    return AudioSpectrumPeaks.holdSeconds.contains(stored)
        ? stored!
        : AudioSpectrumPeaks.untilReset;
  }

  int get peakHold => _prefs?.getInt('openfader.peakHold') ?? 1;
  bool get holdClips => _prefs?.getBool('openfader.holdClips') ?? true;
  bool get largeTargets => _prefs?.getBool('openfader.largeTargets') ?? true;
  bool get selectOnFaderTouch =>
      _prefs?.getBool('openfader.selectOnFaderTouch') ?? true;
  bool get followLastSolo =>
      _prefs?.getBool('openfader.followLastSolo') ?? false;
  static const _exclusiveSoloPrefix = '${MixerScopes.exclusiveSoloKey}.';
  bool exclusiveSolo(String scope) =>
      _scopes?.read(MixerScopes.exclusiveSoloKey, scope) == true;

  // --- channel strips -------------------------------------------------------
  static const stripLayoutKey = 'openfader.stripLayout.v1';

  // Trailing-edge debounce for per-tick drag writes (e.g. the fader-size
  // slider): the in-memory layout updates immediately so the UI stays live,
  // while SharedPreferences persistence waits ~400ms after the last tick.
  StripLayout? _pendingStripLayout;
  Timer? _stripLayoutTimer;
  static const _stripLayoutDebounce = Duration(milliseconds: 400);

  /// Parsed strip layout with defaults fallback on missing/corrupt payloads.
  /// A pending debounced write (if any) wins over the persisted payload.
  StripLayout get stripLayout =>
      _pendingStripLayout ??
      StripLayout.tryDecode(_prefs?.getString(stripLayoutKey)) ??
      StripLayout.defaults();

  Future<void> setStripLayout(StripLayout layout) {
    _stripLayoutTimer?.cancel();
    _stripLayoutTimer = null;
    _pendingStripLayout = null;
    return _set(stripLayoutKey, layout.encode());
  }

  /// Debounced variant for drag/slider ticks: applies [layout] in memory
  /// now (notifyListeners) and persists the latest value on the trailing
  /// edge. Follows the same [_set] persistence path, so save failures still
  /// reload + notify. The singleton lives for the app session, so there is
  /// no dispose to cancel the timer; an immediate [setStripLayout] cancels
  /// any pending trailing write.
  void setStripLayoutDebounced(StripLayout layout) {
    _pendingStripLayout = layout;
    notifyListeners();
    _stripLayoutTimer?.cancel();
    _stripLayoutTimer = Timer(_stripLayoutDebounce, () async {
      final pending = _pendingStripLayout;
      _pendingStripLayout = null;
      _stripLayoutTimer = null;
      if (pending != null) {
        await setStripLayout(pending);
      }
    });
  }

  static const _surfaceKey = MixerScopes.surfaceKey;
  static const _savedSurfacesKey = MixerScopes.savedSurfacesKey;

  String? _scoped(String key, String scope) {
    final value = _scopes?.read(key, scope);
    return value is String ? value : null;
  }

  SurfaceLayout surface(String scope) =>
      SurfaceLayout.decode(_scoped(_surfaceKey, scope));
  Future<void> setSurface(String scope, SurfaceLayout layout) =>
      _set('$_surfaceKey.$scope', jsonEncode(layout.toJson()));
  List<SavedSurface> savedSurfaces(String scope) =>
      SavedSurface.decode(_scoped(_savedSurfacesKey, scope));
  Future<void> saveSurfaces(String scope, List<SavedSurface> layouts) =>
      _set('$_savedSurfacesKey.$scope', SavedSurface.encode(layouts));

  // --- mixer layers ---------------------------------------------------------
  static const layersKey = 'openfader.layers.v1';
  static const activeLayerIdKey = 'openfader.activeLayerId';

  String? _layerData;
  List<MixerLayer> _layers = const [];

  /// Keep stable bindings across meter and fader updates. A reload, import
  /// or failed preferences write invalidates the cached snapshot by value.
  List<MixerLayer> get mixerLayers {
    final raw = _prefs?.getString(layersKey);
    if (raw != _layerData) {
      _layers = MixerLayer.tryDecodeList(raw) ?? const [];
      _layerData = raw;
    }
    if (_scopes?.unsaved == true) return _scopes!.readArrangements(_layers);
    return _layers;
  }

  /// Active layer id; unknown ids fall back to the built-in All layer.
  String get activeMixerLayerId =>
      _prefs?.getString(activeLayerIdKey) ?? MixerLayer.allLayerId;

  MixerLayersState get mixerLayersState => MixerLayersState(
        layers: mixerLayers,
        activeLayerId: activeMixerLayerId,
      );

  Future<void> setMixerLayers(List<MixerLayer> layers) =>
      _set(layersKey, MixerLayer.encodeList(layers));

  // --- selected layer/view (per mixer connection) --------------------------
  static const mixerSelectionPrefix = MixerScopes.selectionKey;

  String _selectionKey(String scope) {
    final trimmed = scope.trim();
    return '$mixerSelectionPrefix.${trimmed.isEmpty ? 'unknown' : trimmed}';
  }

  /// Last layer or native/custom view chosen for [scope]. Null means the
  /// connection has no saved selection yet and the mixer should start on All.
  String? mixerSelection(String scope) {
    final value = _scoped(mixerSelectionPrefix, scope);
    return value == null || value.isEmpty ? null : value;
  }

  Future<void> setMixerSelection(String scope, String selection) =>
      _set(_selectionKey(scope), selection);

  // --- mixes ------------------------------------------------------------------
  bool get autoBackup => _prefs?.getBool('openfader.autoBackup') ?? true;
  String get backupCreatedAt =>
      _prefs?.getString('openfader.backupCreatedAt') ?? '';

  Future<SharedPreferences> _store() async {
    final p = _prefs ?? await SharedPreferences.getInstance();
    _prefs ??= p;
    return p;
  }

  Future<void> _remove(SharedPreferences p, String key) async {
    if (await p.remove(key)) return;
    await p.reload();
    notifyListeners();
    throw StateError("The preference could not be removed.");
  }

  Future<void> _set<T>(String key, T value) async {
    final p = await _store();
    final bool saved;
    try {
      if (value is bool) {
        saved = await p.setBool(key, value);
      } else if (value is int) {
        saved = await p.setInt(key, value);
      } else {
        saved = await p.setString(key, value as String);
      }
    } catch (_) {
      // SharedPreferences updates its cache before calling the platform. A
      // thrown save must recover that cache just like a false save result.
      await p.reload();
      notifyListeners();
      rethrow;
    }
    if (!saved) {
      await p.reload();
      notifyListeners();
      throw StateError("The preference could not be saved.");
    }
    notifyListeners();
  }

  List<MonitorGroup> monitorGroups(String scope) {
    const invalid = MonitorGroupException('Saved groups are unreadable.');
    try {
      final raw = _scopes?.readGroups(scope);
      if (raw == null) return const [];
      final data = jsonDecode(raw);
      if (data is! List) throw invalid;
      final groups = <MonitorGroup>[];
      final ids = <String>{};
      for (final row in data) {
        if (row is! Map || row['id'] is! String || row['name'] is! String ||
            row['strips'] is! List) {
          throw invalid;
        }
        final group = MonitorGroup(
          id: row['id'] as String,
          name: row['name'] as String,
          strips: List<String>.from(row['strips'] as List),
          pairs: MonitorGroup.readPairs(row) ?? (throw invalid),
        );
        if (!group.valid || !ids.add(group.id)) throw invalid;
        groups.add(group);
      }
      return List.unmodifiable(groups);
    } catch (_) {
      // Never silently trim a malformed membership or overwrite the list.
      throw invalid;
    }
  }

  Future<void> saveMonitorGroups(String scope, List<MonitorGroup> groups) =>
      _set('${MixerScopes.groupsKey}.$scope', jsonEncode(groups));

  List<CustomMixerView> mixerViews(String scope) {
    try {
      final data =
          jsonDecode(_scoped(MixerScopes.viewsKey, scope) ?? '[]');
      if (data is! List) return const [];
      return [
        for (final row in data)
          if (row is Map &&
              row['id'] is String &&
              row['name'] is String &&
              row['strips'] is List)
            CustomMixerView(
                id: row['id'] as String,
                name: row['name'] as String,
                stripKeys: List.unmodifiable(<String>{
                  for (final key in (row['strips'] as List))
                    if (key is String && key.isNotEmpty) key,
                })),
      ];
    } catch (_) {
      return const [];
    }
  }

  Future<void> saveMixerViews(String scope, List<CustomMixerView> views) =>
      _set(
          '${MixerScopes.viewsKey}.$scope',
          jsonEncode([
            for (final view in views)
              {
                'id': view.id,
                'name': view.name,
                'strips': view.stripKeys.toList()
              }
          ]));

  Future<void> setAutoFind(bool v) => _set('openfader.autoFind', v);
  Future<void> setReconnectLast(bool v) => _set('openfader.reconnectLast', v);
  Future<void> setReconnectArmed(bool v) => _set('openfader.reconnectArmed', v);
  Future<void> setStartupDest(String v) => _set('openfader.startupDest', v);
  Future<void> setLastMixerAddr(String v) => _set('openfader.lastMixerAddr', v);
  Future<void> setAppearance(String v) {
    if (!_appearances.contains(v)) throw ArgumentError.value(v);
    return _set('openfader.appearance', v);
  }

  Future<void> setAccent(String v) {
    if (!_accents.contains(v)) throw ArgumentError.value(v);
    return _set('openfader.accent', v);
  }

  Future<void> setInterfaceSize(String v) => _set('openfader.interfaceSize', v);
  Future<void> setKeepAwake(bool v) async {
    await _set('openfader.keepAwake', v);
    _applyWakeLock();
  }

  Future<void> setMeterRate(int v) => _set('openfader.meterRate', v);
  Future<void> setSpectrumPeakHold(int v) =>
      _set('openfader.spectrumPeakHold', v);
  Future<void> setPeakHold(int v) => _set('openfader.peakHold', v);
  Future<void> setHoldClips(bool v) => _set('openfader.holdClips', v);
  Future<void> setLargeTargets(bool v) => _set('openfader.largeTargets', v);
  Future<void> setSelectOnFaderTouch(bool v) =>
      _set('openfader.selectOnFaderTouch', v);
  Future<void> setFollowLastSolo(bool v) => _set('openfader.followLastSolo', v);
  Future<void> setExclusiveSolo(String scope, bool v) =>
      _set('$_exclusiveSoloPrefix$scope', v);
  Future<void> setAutoBackup(bool v) => _set('openfader.autoBackup', v);
  Future<void> setBackupCreatedAt(String v) =>
      _set('openfader.backupCreatedAt', v);

  void _applyWakeLock() {
    unawaited(WakelockPlus.toggle(enable: keepAwake).catchError((Object error) {
      // Some desktop sessions have no inhibition portal. That must not stop
      // startup or leave a preference change as an unhandled async error.
      debugPrint('Keep-awake is unavailable in this desktop session: $error');
    }));
  }

  /// Restore display, meter, and connection defaults. Access limits, mixes,
  /// recents, addresses, layers and saved layouts are untouched. Separate
  /// destructive actions own those.
  Future<void> resetToDefaults() async {
    final p = await _store();
    for (final key in [
      'openfader.talkbackMode',
      'openfader.autoFind',
      'openfader.reconnectLast',
      'openfader.reconnectArmed',
      'openfader.rememberRecents',
      'openfader.startupDest',
      'openfader.appearance',
      'openfader.accent',
      'openfader.interfaceSize',
      'openfader.keepAwake',
      'openfader.meterRate',
      'openfader.peakHold',
      'openfader.spectrumPeakHold',
      'openfader.holdClips',
      'openfader.largeTargets',
      'openfader.selectOnFaderTouch',
      'openfader.followLastSolo',
      ...p.getKeys().where((key) => key.startsWith(_exclusiveSoloPrefix)),
      'openfader.autoBackup',
    ]) {
      await _remove(p, key);
    }
    _applyWakeLock();
    notifyListeners();
  }

  /// Delete every layer, view, saved layout and strip setting on this device.
  Future<void> deleteLayouts() async {
    final p = await _store();
    _stripLayoutTimer?.cancel();
    _pendingStripLayout = null;
    for (final key in p.getKeys().where((key) =>
        key == stripLayoutKey ||
        key == layersKey ||
        key == activeLayerIdKey ||
        key.startsWith('$mixerSelectionPrefix.') ||
        key.startsWith('$_surfaceKey.') ||
        key.startsWith('$_savedSurfacesKey.') ||
        key.startsWith('${MixerScopes.viewsKey}.'))) {
      await _remove(p, key);
    }
    notifyListeners();
  }

  /// Reset app data while preserving access policy. Only authenticated access
  /// controls can remove its passcode; forgotten codes require an OS app reset.
  Future<void> clearAll() async {
    await ensureInitialized();
    requireAccessEditable();
    final icons = channelIcons;
    await icons?.prepareForReset();
    final p = await _store();
    for (final key in p.getKeys().where(
          (k) =>
              k.startsWith('openfader.') &&
              k != _accessKey &&
              k != 'openfader.accessLimits.v1',
        )) {
      await _remove(p, key);
    }

    await icons?.removeManagedImages();
    _scopes = MixerScopes(p);
    channelIcons = ChannelIconRepository(p);
    await channelIcons!.initialize();
    _applyWakeLock();
    notifyListeners();
  }
}
