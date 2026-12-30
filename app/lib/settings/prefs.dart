// Typed app preferences over SharedPreferences. One instance lives for the
// app session (`PrefsService.instance`); UI reads it directly and listens
// for the knobs that need live apply.
library;

import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../core/access_policy.dart';
import '../core/audio_spectrum_peaks.dart';
import '../core/talkback_gesture.dart';
import '../core/monitor_group.dart';
import '../core/name_action.dart';
import '../core/screen_awake.dart';
import '../core/support_folder.dart';
import '../mixer/layout_file.dart';
import '../mixer/layout_match.dart';
import '../palette.dart';
import '../mixer/layout_setups.dart';
import '../mixer/start_layout.dart';
import '../mixer/mixer_layers.dart';
import '../mixer/mixer_setup.dart';
import 'beside.dart';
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

  /// Null where the value of [key] is of another type.
  T? _read<T>(String key) {
    final value = _prefs?.get(key);
    return value is T ? value : null;
  }

  static Future<void> ensureInitialized() => _initializing ??= _initialize();
  static Future<void> _initialize() async {
    // Looked up beside the settings. Whoever needs it reports a failure.
    supportFolder().ignore();
    try {
      final prefs = instance._prefs = await SharedPreferences.getInstance();
      if (!prefs.containsKey(_newKey)) {
        await prefs.setBool(_newKey, prefs.getKeys().isEmpty);
      }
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

  /// Another window of the app changed [keys]. The store has them already.
  void changedOutside(Iterable<String> keys) {
    final prefs = _prefs;
    if (prefs == null || keys.isEmpty) return;
    final changed = keys.toSet();
    if (changed.contains(_accessKey) || changed.contains(_accessLimitsKey)) {
      _accessPolicy = null;
      _accessRevision++;
    }
    if (changed.contains(ChannelIconRepository.storageKey)) {
      final icons = ChannelIconRepository(prefs);
      unawaited(icons.initialize().then((_) {
        channelIcons = icons;
        notifyListeners();
      }));
    }
    if (changed.contains(_keepAwakeKey)) _applyWakeLock();
    notifyListeners();
  }

  /// Whether this version is the first one here. An update asks nothing new.
  static const _newKey = 'openfader.newInstall';

  static const _accessKey = 'openfader.accessPolicy.v2';
  static const _accessLimitsKey = 'openfader.accessLimits.v1';
  AccessPolicy? _accessPolicy;
  bool _accessSaving = false;
  int _accessRevision = 0;
  bool get accessSaving => _accessSaving;
  int get accessRevision => _accessRevision;

  /// Read a committed snapshot, never SharedPreferences' optimistic cache.
  AccessPolicy get accessPolicy => _accessPolicy ??= AccessPolicy.decode(
        _read<String>(_accessKey),
        _read<String>(_accessLimitsKey),
      );
  Set<String> get blockedAccess => accessPolicy.blocked;

  void requireAccessEditable() {
    if (accessSaving || accessPolicy.locked) {
      throw StateError('Unlock this device’s access limits first.');
    }
  }

  Future<void> _saveAccess(AccessPolicy next) async {
    if (_accessSaving) throw StateError('The last change is still being saved.');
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

  /// After a few wrong passcodes in a row each further one has to wait.
  void _requirePasscode(String passcode) {
    const free = 5, pause = Duration(seconds: 30);
    if (_wrongPasscodes >= free && _wrongPasscode.elapsed < pause) {
      final left = (pause - _wrongPasscode.elapsed).inSeconds + 1;
      throw StateError('Too many wrong passcodes. Wait $left s.');
    }
    try {
      accessPolicy.requirePasscode(passcode);
    } catch (_) {
      _wrongPasscodes++;
      _wrongPasscode
        ..reset()
        ..start();
      rethrow;
    }
    _wrongPasscodes = 0;
  }

  int _wrongPasscodes = 0;
  final _wrongPasscode = Stopwatch();

  Future<void> unlockAccess(String passcode) async {
    await ensureInitialized();
    _requirePasscode(passcode);
    await _saveAccess(accessPolicy.copyWith(locked: false));
  }

  Future<void> changeAccessPasscode(
    String current,
    String next,
    String confirmation,
  ) async {
    await ensureInitialized();
    requireAccessEditable();
    _requirePasscode(current);
    AccessPolicy.validatePasscode(next, confirmation);
    await _saveAccess(accessPolicy.copyWith(passcode: next));
  }

  Future<void> removeAccessPasscode(String current) async {
    await ensureInitialized();
    requireAccessEditable();
    _requirePasscode(current);
    await _saveAccess(accessPolicy.copyWith(passcode: ''));
  }

  /// The mixer that was here last. Its layout stays while there is none.
  String? get lastMixerScope => _read<String>(_lastScopeKey);
  static const _lastScopeKey = 'openfader.lastMixerScope';
  void keepLastMixerScope(String scope) {
    if (scope != lastMixerScope) {
      unawaited(_prefs?.setString(_lastScopeKey, scope));
    }
  }

  /// Where layouts for this mixer are saved. The first call for a mixer
  /// copies what an earlier version saved under its network address.
  String mixerScope({
    required String driver,
    required String model,
    required String name,
    required String address,
    bool offline = false,
  }) {
    final (scope, saving) = offline
        ? _scopes!.openOffline(driver: driver, model: model, address: address)
        : _scopes!.open(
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
  bool get autoFind => _read<bool>('openfader.autoFind') ?? true;
  bool get reconnectLast => _read<bool>('openfader.reconnectLast') ?? true;

  /// False after an explicit disconnect until the next successful hardware
  /// connect. Keeps a cold start from re-dialling a desk the user just left.
  bool get reconnectArmed =>
      _read<bool>('openfader.reconnectArmed') ?? true;
  String get startupDest =>
      _read<String>('openfader.startupDest') ?? 'connections';
  String get lastMixerAddr =>
      _read<String>('openfader.lastMixerAddr') ?? '';

  /// A local gesture preference, never a native mixer mode write.
  TalkbackModePreference get talkbackMode =>
      TalkbackModePreference.values.firstWhere(
        (mode) => mode.name == _read<String>('openfader.talkbackMode'),
        orElse: () => TalkbackModePreference.momentary,
      );
  Future<void> setTalkbackMode(TalkbackModePreference mode) =>
      _set('openfader.talkbackMode', mode.name);

  // --- appearance -----------------------------------------------------------
  static const _appearances = ['dark', 'light'];
  static const _accents = ['lime', 'ocean', 'violet'];

  /// Too close to the solo color. Whoever had it gets the first one.
  static const _formerAccent = 'amber';
  String get appearance =>
      _choice('openfader.appearance', _appearances, 'dark');
  static bool _isAccent(String? value) =>
      value == _formerAccent ||
      _accents.contains(value) ||
      ConsolePalette.isAccentCode(value);
  String get accent {
    final value = _read<String>('openfader.accent');
    return _isAccent(value) ? _allowedAccent(value!) : 'lime';
  }

  static String _allowedAccent(String value) =>
      value == _formerAccent
      ? _accents.first
      : _accents.contains(value)
      ? value
      : ConsolePalette.allowedAccent(value);

  bool get highContrast => _read<bool>('openfader.highContrast') ?? false;
  Future<void> setHighContrast(bool v) => _set('openfader.highContrast', v);

  String _choice(String key, List<String> choices, String fallback) {
    final value = _read<String>(key);
    return choices.contains(value) ? value! : fallback;
  }

  String get interfaceSize =>
      _read<String>('openfader.interfaceSize') ?? 'comfortable';
  static const _keepAwakeKey = 'openfader.keepAwake';
  bool get keepAwake => _read<bool>(_keepAwakeKey) ?? true;

  /// The text of each interface size, from small to large.
  static const _textScales = {
    'compact': .9,
    'comfortable': 1.0,
    'large': 1.12,
    'larger': 1.3,
    'largest': 1.6,
  };

  /// With the text size of the device, up to what the pages have room for.
  static double _scaleOf(String size, double device) =>
      ((_textScales[size] ?? 1) * device).clamp(.9, 1.6);
  double textScaleWith(double device) => _scaleOf(interfaceSize, device);

  /// The interface sizes that differ on a device with this text size. Its own
  /// large text can leave no room for the largest ones.
  static List<String> interfaceSizesOn(double device) {
    final sizes = <String>[];
    for (final size in _textScales.keys) {
      if (sizes.isNotEmpty &&
          _scaleOf(size, device) - _scaleOf(sizes.last, device) < .02) {
        // The usual one has the same text there, and other spaces.
        if (size != 'comfortable') continue;
      }
      sizes.add(size);
    }
    return sizes;
  }

  /// The one of [interfaceSizesOn] that looks as the chosen one does.
  String interfaceSizeOn(double device) {
    final sizes = interfaceSizesOn(device);
    return sizes.contains(interfaceSize)
        ? interfaceSize
        : sizes.lastWhere(
            (size) =>
                _scaleOf(size, device) <= textScaleWith(device),
            orElse: () => sizes.first,
          );
  }

  // --- meters ----------------------------------------------------------------
  int get meterRate =>
      _read<int>('openfader.meterRate')?.clamp(10, 60) ?? 30;

  /// Seconds an analyzer peak stays, or [AudioSpectrumPeaks.untilReset].
  int get spectrumPeakHold {
    final stored = _read<int>('openfader.spectrumPeakHold');
    return AudioSpectrumPeaks.holdSeconds.contains(stored)
        ? stored!
        : AudioSpectrumPeaks.untilReset;
  }

  int get peakHold => _read<int>('openfader.peakHold')?.clamp(0, 60) ?? 1;
  bool get holdClips => _read<bool>('openfader.holdClips') ?? true;
  bool get largeTargets => _read<bool>('openfader.largeTargets') ?? true;
  bool get selectOnFaderTouch =>
      _read<bool>('openfader.selectOnFaderTouch') ?? true;
  bool get followLastSolo =>
      _read<bool>('openfader.followLastSolo') ?? false;
  NameGestures get nameGestures => (
    tap: NameAction.read(
      _read<String>('openfader.nameTap'),
      standardNameGestures.tap,
    ),
    doubleTap: NameAction.read(
      _read<String>('openfader.nameDoubleTap'),
      standardNameGestures.doubleTap,
    ),
    hold: NameAction.read(
      _read<String>('openfader.nameHold'),
      standardNameGestures.hold,
    ),
  );
  static const _exclusiveSoloPrefix = '${MixerScopes.exclusiveSoloKey}.';
  bool exclusiveSolo(String scope) =>
      _scopes?.read(MixerScopes.exclusiveSoloKey, scope) == true;

  // --- locked mutes (per mixer) ----------------------------------------------
  (String, Set<String>)? _muteLocks;

  /// Strips whose mute does not answer to a tap.
  Set<String> muteLocks(String scope) {
    final saved = _scopes?.read(MixerScopes.muteLocksKey, scope);
    if (saved is! String) return const {};
    final cached = _muteLocks;
    if (cached != null && cached.$1 == saved) return cached.$2;
    final keys = {...saved.split('\n')}..remove('');
    _muteLocks = (saved, keys);
    return keys;
  }

  Future<void> setMuteLocks(String scope, Set<String> keys) =>
      _set('${MixerScopes.muteLocksKey}.$scope', keys.join('\n'));

  // --- control surface (this device) -----------------------------------------
  static const _midiKey = 'openfader.midi.v1';

  /// Null before the settings are read, and empty without a control surface.
  String? get midiSetup =>
      _prefs == null ? null : _prefs!.getString(_midiKey) ?? '{}';

  Future<void> setMidiSetup(String setup) async {
    final prefs = await _store();
    await prefs.setString(_midiKey, setup);
  }

  // --- joining ---------------------------------------------------------------
  static const _joinNameKey = 'openfader.joinName';

  /// The name this device joined with last, or empty.
  String get joinName => _read<String>(_joinNameKey) ?? '';

  Future<void> setJoinName(String name) async {
    final prefs = await _store();
    await prefs.setString(_joinNameKey, name);
  }

  // --- group faders (per mixer) ----------------------------------------------
  static const _groupFadersKey = 'openfader.groupFaders';

  /// Where the group faders of a mixer are, by the ID of each.
  Map<String, Object?> groupFaders(String scope) {
    try {
      final saved = jsonDecode(
        _read<String>('$_groupFadersKey.$scope') ?? '{}',
      );
      return saved is Map<String, Object?> ? saved : {};
    } catch (_) {
      return {};
    }
  }

  /// Nothing on screen reads this, so nothing is built again.
  Future<void> setGroupFaders(
    String scope,
    Map<String, Object?> faders,
  ) async {
    final prefs = await _store();
    await prefs.setString('$_groupFadersKey.$scope', jsonEncode(faders));
  }

  // --- mixer layout ----------------------------------------------------------
  MixerSetup? _setup;
  (String?, int, String?)? _setupSource;

  /// Pages, strips and surfaces. A failed save or a reload brings back what
  /// is stored, so the snapshot is compared with it.
  MixerSetup get setup {
    final prefs = _prefs;
    final scopes = _scopes;
    if (prefs == null || scopes == null) return const MixerSetup();
    final sizes = prefs.getString(MixerSetup.sizesKey);
    final source = (prefs.getString(MixerSetup.key), scopes.unsaved, sizes);
    final current = _setup;
    if (current != null && source == _setupSource) return current;
    _setupSource = source;
    return _setup = scopes.adoptUnsaved(
      MixerSetup.load(prefs).withSizes(sizes),
    );
  }

  /// A mixer with setups has a layout of its own, and so has one on which a
  /// whole layout was opened. All others share one: an edit on any of them
  /// counts for the others too, and never for a mixer with its own.
  OwnLayouts _own(String scope) {
    final raw = _scopes?.read(MixerScopes.ownLayoutKey, scope);
    if (raw is! String) return const OwnLayouts(null, null);
    final sizes = _read<String>('${MixerSetup.sizesKey}.$scope');
    final cached = _owns[scope];
    if (cached != null && cached.$1 == raw && cached.$2 == sizes) {
      return cached.$3;
    }
    final own = OwnLayouts.decode(raw, scope, sizes);
    _owns[scope] = (raw, sizes, own);
    return own;
  }

  final _owns = <String, (String, String?, OwnLayouts)>{};

  Future<void> _saveOwn(
    String scope,
    OwnLayout? now,
    OwnLayout? before,
  ) async {
    await _saveSizes('.$scope', now?.file.setup);
    await _set(
      '${MixerScopes.ownLayoutKey}.$scope',
      OwnLayouts(now, before).encode(),
    );
  }

  Future<void> _saveShared(MixerSetup layout) async {
    await _saveSizes('', layout);
    await _set(MixerSetup.key, layout.encode());
  }

  /// Beside the layout, for when an earlier version of the app saves that.
  Future<void> _saveSizes(String of, MixerSetup? layout) async {
    final key = '${MixerSetup.sizesKey}$of', sizes = layout?.encodeSizes();
    if (sizes != null) return _set(key, sizes);
    final p = await _store();
    if (p.containsKey(key)) await _remove(p, key);
  }

  /// What the mixer at [scope] shows.
  MixerSetup layoutOf(String scope) => _own(scope).layout ?? setup;

  Future<void> saveLayout(MixerSetup layout, String scope) {
    final OwnLayouts(:now, :before) = _own(scope);
    return now == null
        ? _saveShared(layout)
        : _saveOwn(
            scope,
            OwnLayout(
              now.setup,
              LayoutFile(
                layout.share(scope),
                appearance: now.file.appearance,
                accent: now.file.accent,
              ),
            ),
            before,
          );
  }

  OwnLayout _present(String scope, {bool colors = false}) => OwnLayout(
    layoutSetup(scope),
    colors ? layoutFile(scope) : LayoutFile(layoutOf(scope).share(scope)),
  );

  bool hasPreviousLayout(String scope) {
    final own = _own(scope);
    if (own.before != null) return true;
    final raw = _read<String>(MixerSetup.previousKey);
    return own.now == null && raw != null && _changedOn(raw, scope);
  }

  /// Whether the shared layout was last changed on this mixer, or on all.
  bool _changedOn(String raw, String scope) {
    try {
      final data = jsonDecode(raw);
      return data is Map && (data['mixer'] ?? scope) == scope;
    } on FormatException {
      return false;
    }
  }

  /// The shared layout, to go back to on [scope]. Null is every mixer.
  Future<void> _keepShared(String? scope, {bool colors = false}) => _set(
    MixerSetup.previousKey,
    jsonEncode({
      ...jsonDecode(
            utf8.decode(
              LayoutFile(
                setup,
                appearance: colors ? appearance : null,
                accent: colors ? accent : null,
              ).encode(),
            ),
          )
          as Map,
      'mixer': ?scope,
    }),
  );

  /// Before a change by hand: something to go back to, and a backup.
  Future<void> keepPreviousLayout(String scope) async {
    await _backUpPresent(scope);
    final own = _own(scope);
    if (own.now case final now?) {
      await _saveOwn(scope, now, _present(scope));
    } else {
      await _keepShared(scope);
      if (own.before != null) await _saveOwn(scope, null, null);
    }
  }

  LayoutFile layoutFile(String scope) => LayoutFile(
    layoutOf(scope).share(scope),
    appearance: appearance,
    accent: accent,
  );

  /// Replaces the whole layout of this mixer, and of no other.
  Future<void> openLayout(LayoutFile file, String scope) async {
    await _backUpPresent(scope);
    await _saveOwn(
      scope,
      OwnLayout(layoutSetup(scope), file),
      _present(scope, colors: file.accent != null),
    );
    await _useColors(file);
  }

  static String _content(MixerSetup shared) =>
      jsonEncode(jsonDecode(shared.encode()));

  /// Whether nobody edited the layout of this mixer, so choosing what to do
  /// can still choose how it looks.
  bool canStartWith(String scope) {
    if (_read<bool>(_newKey) != true || _hasSetups(scope)) return false;
    final present = _content(layoutOf(scope).share(scope));
    return StartLayout.values.any(
      (start) => _content(start.file.setup) == present,
    );
  }

  /// The starting layout for [start], unless the present one was edited.
  Future<void> startWith(StartLayout start, String scope) async {
    if (!canStartWith(scope)) return;
    final own = _own(scope);
    if (_content(layoutOf(scope).share(scope)) == _content(start.file.setup)) {
      return;
    }
    // The untouched layout is the shared one, as long as that is untouched.
    final shared =
        _content(setup.share(scope)) == _content(start.file.setup);
    await _saveOwn(
      scope,
      shared ? null : OwnLayout(layoutSetup(scope), start.file),
      own.before,
    );
  }

  /// Swaps, so doing it twice changes nothing.
  Future<void> restorePreviousLayout(String scope) async {
    final OwnLayouts(:now, :before) = _own(scope);
    if (before == null) return _restoreShared(scope);
    if (before.setups case final setups? when !_hasSetups(scope)) {
      // What came after the deletion is in no setup, so only a backup has it.
      await _backUpPresent(scope);
      await _set('${MixerScopes.setupsKey}.$scope', setups);
      return _saveOwn(scope, OwnLayout(before.setup, before.file), null);
    }
    if (now != null && now.setup != before.setup) {
      await _saveSetups(scope, layoutSetups(scope));
    } else {
      await _backUpPresent(scope);
    }
    // Colors chosen since then stay.
    final back =
        before.file.accent != null &&
        (now?.file.accent == null ||
            now?.file.accent == accent &&
                now?.file.appearance == appearance);
    final present = _present(scope, colors: back);
    // Without setups, and back at the shared layout, it is shared again.
    final shared =
        !_hasSetups(scope) &&
        _content(setup.share(scope)) == _content(before.file.setup);
    await _saveOwn(
      scope,
      shared ? null : OwnLayout(before.setup, before.file),
      present,
    );
    if (back) await _useColors(before.file);
  }

  Future<void> _restoreShared(String scope) async {
    if (!hasPreviousLayout(scope)) {
      throw StateError('There is no earlier layout for this mixer.');
    }
    final raw = _prefs!.getString(MixerSetup.previousKey)!;
    final file = LayoutFile.parse(utf8.encode(raw));
    final mixer = (jsonDecode(raw) as Map)['mixer'];
    await _backUpPresent(scope);
    await _keepShared(
      mixer is String ? mixer : null,
      colors: file.accent != null,
    );
    await _saveShared(file.setup);
    await _useColors(file);
  }

  Future<void> _useColors(LayoutFile file) async {
    if (_appearances.contains(file.appearance)) {
      await setAppearance(file.appearance!);
    }
    if (_isAccent(file.accent)) await setAccent(file.accent!);
  }

  /// The setup in use for [scope]. Its layout is the present one.
  String layoutSetup(String scope) =>
      _own(scope).now?.setup ?? LayoutSetup.firstId;

  bool _hasSetups(String scope) =>
      _scopes?.read(MixerScopes.setupsKey, scope) != null;

  /// All setups of [scope], also the one in use before any was named.
  List<LayoutSetup> layoutSetups(String scope) {
    final id = layoutSetup(scope);
    final saved = LayoutSetup.decodeAll(
      _scopes?.read(MixerScopes.setupsKey, scope),
    );
    if (saved.any((setup) => setup.id == id)) return saved;
    var name = LayoutSetup.firstName;
    for (var n = 2; saved.any((setup) => setup.name == name); n++) {
      name = '${LayoutSetup.firstName} $n';
    }
    return [LayoutSetup(id, name), ...saved];
  }

  String _setupsText(String scope, List<LayoutSetup> setups) {
    final now = _present(scope);
    return jsonEncode([
      for (final setup in setups)
        setup.id == now.setup
            ? LayoutSetup(setup.id, setup.name, now.file)
            : setup,
    ]);
  }

  /// Saves [setups] with the present layout in the one in use.
  Future<void> _saveSetups(String scope, List<LayoutSetup> setups) =>
      _set('${MixerScopes.setupsKey}.$scope', _setupsText(scope, setups));

  /// All setups of [scope], each with the layout it has now.
  List<LayoutSetup> fullLayoutSetups(String scope) => [
    for (final setup in LayoutSetup.decodeAll(
      _setupsText(scope, layoutSetups(scope)),
    ))
      if (setup.file != null) setup,
  ];

  /// Adds setups of a backup beside the present ones. The one in use stays,
  /// and one that is here already is left out.
  Future<void> addLayouts(String scope, List<LayoutSetup> added) async {
    String content(LayoutSetup setup) => _content(setup.file!.setup);
    final own = fullLayoutSetups(scope);
    final names = {
      for (final setup in layoutSetups(scope)) setup.name.toLowerCase(),
    };
    final next = <LayoutSetup>[];
    for (final setup in added) {
      final same = content(setup);
      if ([...own, ...next].any(
        (other) => other.name.startsWith(setup.name) && content(other) == same,
      )) {
        continue;
      }
      final name = freeName(
        setup.name,
        (name) => names.contains(name.toLowerCase()),
        max: 36,
      );
      names.add(name.toLowerCase());
      next.add(
        LayoutSetup('${MixerLayer.newId()}_${next.length}', name, setup.file),
      );
    }
    if (next.isEmpty) return;
    await _saveSetups(scope, [...layoutSetups(scope), ...next]);
  }

  /// A copy of the present layout, in use from now on.
  Future<void> addLayoutSetup(String scope, String name) async {
    final id = MixerLayer.newId();
    final present = _present(scope);
    await _saveSetups(scope, [
      ...layoutSetups(scope),
      LayoutSetup(id, name, present.file),
    ]);
    await _saveOwn(scope, OwnLayout(id, present.file), present);
  }

  /// The setup that was in use keeps its layout first. With [fit] the setup
  /// came from another mixer, and is used as it fits here.
  Future<void> useLayoutSetup(
    String scope,
    String id, {
    LayoutFit? fit,
  }) async {
    if (id == layoutSetup(scope)) return;
    final setups = layoutSetups(scope);
    final file = setups.where((setup) => setup.id == id).firstOrNull?.file;
    if (file == null) throw StateError('This layout could not be read.');
    await _saveSetups(scope, setups);
    if (fit?.note != null) {
      // The whole one stays in the earlier layouts.
      final name = setups.firstWhere((setup) => setup.id == id).name;
      await _backUpLayout(scope, file, name: name);
    }
    await _saveOwn(
      scope,
      OwnLayout(
        id,
        fit == null
            ? file
            : LayoutFile(
                fit.setup,
                appearance: file.appearance,
                accent: file.accent,
              ),
      ),
      _present(scope),
    );
  }

  Future<void> renameLayoutSetup(String scope, String id, String name) =>
      _saveSetups(scope, [
        for (final setup in layoutSetups(scope))
          setup.id == id ? setup.renamed(name) : setup,
      ]);

  /// Not for the one in use. A backup of it stays.
  Future<void> deleteLayoutSetup(String scope, String id) async {
    if (id == layoutSetup(scope)) {
      throw StateError('Choose another layout first.');
    }
    final setups = layoutSetups(scope);
    for (final setup in setups) {
      if (setup.id != id) continue;
      if (setup.file case final file?) {
        await _backUpLayout(scope, file, name: setup.name);
      }
    }
    await _saveSetups(scope, [
      for (final setup in setups)
        if (setup.id != id) setup,
    ]);
  }

  List<LayoutBackup> layoutBackups(String scope) => LayoutBackup.decodeAll(
    _scopes?.read(MixerScopes.backupsKey, scope),
  );

  Future<void> _backUpPresent(String scope) async {
    if (autoBackup) await _backUpLayout(scope, _present(scope).file);
  }

  Future<void> _backUpLayout(String scope, LayoutFile file, {String? name}) {
    final id = layoutSetup(scope);
    return _set(
      '${MixerScopes.backupsKey}.$scope',
      jsonEncode(
        LayoutBackup.add(
          layoutBackups(scope),
          LayoutBackup(
            DateTime.now(),
            name ??
                layoutSetups(scope).firstWhere((setup) => setup.id == id).name,
            file,
          ),
        ),
      ),
    );
  }

  // --- selected layer/view (per mixer connection) --------------------------
  static const mixerSelectionPrefix = MixerScopes.selectionKey;

  String _selectionKey(String scope) {
    final trimmed = scope.trim();
    return '$mixerSelectionPrefix.${trimmed.isEmpty ? 'unknown' : trimmed}';
  }

  /// Last layer or native/custom view chosen for [scope]. Null means the
  /// connection has no saved selection yet and the mixer should start on All.
  String? mixerSelection(String scope) {
    final value =
        _selections[scope] ?? _scopes?.read(mixerSelectionPrefix, scope);
    if (value is! String || value.isEmpty) return null;
    // Custom views are pages now.
    return value.startsWith('custom:')
        ? value.replaceFirst('custom:', 'layer:')
        : value;
  }

  /// Choices of this run, so a new one counts before it is stored.
  final _selections = <String, String>{};

  Future<void> setMixerSelection(String scope, String selection) async {
    final before = mixerSelection(scope);
    _selections[scope] = selection;
    try {
      await _set(_selectionKey(scope), selection);
    } catch (_) {
      if (_selections[scope] == selection) {
        before == null
            ? _selections.remove(scope)
            : _selections[scope] = before;
        notifyListeners();
      }
      rethrow;
    }
  }

  // --- mixes ------------------------------------------------------------------
  bool get autoBackup => _read<bool>('openfader.autoBackup') ?? true;

  bool get liveHelp => _read<bool>('openfader.liveHelp') ?? false;
  Future<void> setLiveHelp(bool v) => _set('openfader.liveHelp', v);

  bool get autoUpdate => _read<bool>('openfader.autoUpdate') ?? true;
  Future<void> setAutoUpdate(bool v) => _set('openfader.autoUpdate', v);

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
    if (p.get(key) == value) return;
    var saved = false;
    try {
      final saving = value is bool
          ? p.setBool(key, value)
          : value is int
          ? p.setInt(key, value)
          : p.setString(key, value as String);
      // It counts at once. A slow disk must not hold up a switch. Each change
      // builds the whole app again, so this is told once.
      notifyListeners();
      saved = await saving;
    } finally {
      // The preferences have it before it is saved, so take it back.
      if (!saved) {
        await p.reload();
        notifyListeners();
      }
    }
    if (!saved) throw StateError("The preference could not be saved.");
  }

  List<MonitorGroup> monitorGroups(String scope) {
    const invalid = MonitorGroupException('The saved groups cannot be read.');
    try {
      final raw = _scopes?.readGroups(scope);
      if (raw == null) return const [];
      return MonitorGroup.readList(jsonDecode(raw)) ?? (throw invalid);
    } catch (_) {
      // Never silently trim a malformed membership or overwrite the list.
      throw invalid;
    }
  }

  Future<void> saveMonitorGroups(String scope, List<MonitorGroup> groups) =>
      _set('${MixerScopes.groupsKey}.$scope', jsonEncode(groups));

  /// What was decided about sharing the groups of [scope]: the ids of those
  /// that are in a list of a host, by list, and under no name those that stay
  /// on this device only.
  Map<String, Set<String>> groupsDecided(String scope) {
    final saved = _read<String>('$_groupsDecidedKey.$scope');
    if (saved == null) return {};
    try {
      return {
        for (final MapEntry(:key, :value)
            in (jsonDecode(saved) as Map<String, dynamic>).entries)
          key: {...(value as List).cast<String>()},
      };
    } catch (_) {
      // It only asks again.
      return {};
    }
  }

  static const _groupsDecidedKey = 'openfader.groupsDecided';
  Future<void> saveGroupsDecided(
    String scope,
    Map<String, Set<String>> decided,
  ) => _set(
    '$_groupsDecidedKey.$scope',
    jsonEncode({for (final e in decided.entries) e.key: e.value.toList()}),
  );

  Future<void> setAutoFind(bool v) => _set('openfader.autoFind', v);
  Future<void> setReconnectLast(bool v) => _set('openfader.reconnectLast', v);
  Future<void> setReconnectArmed(bool v) => _set('openfader.reconnectArmed', v);
  Future<void> setStartupDest(String v) => _set('openfader.startupDest', v);
  static const _roleKey = 'openfader.lastRole';
  static const _pageKey = 'openfader.lastPage';

  /// How this mixer was being mixed: 'front', a monitor mix, or '' when that
  /// must be chosen.
  String lastRole(String addr) => _lastOf(_roleKey, addr);

  Future<void> setLastRole(String addr, String role) =>
      _setLastOf(_roleKey, addr, role);

  /// The page of this mixer that was open, or ''.
  String lastPage(String addr) => _lastOf(_pageKey, addr);

  Future<void> setLastPage(String addr, String page) =>
      _setLastOf(_pageKey, addr, page);

  /// Older mixers make room for new ones.
  static const _mixersKept = 32;

  /// The list has an address and its value in turn, the newest first.
  String _lastOf(String key, String addr) {
    final saved = _prefs?.getStringList(key) ?? const [];
    for (var i = 0; i + 1 < saved.length; i += 2) {
      if (saved[i] == addr) return saved[i + 1];
    }
    return '';
  }

  Future<void> _setLastOf(String key, String addr, String value) async {
    final prefs = await _store();
    final saved = prefs.getStringList(key) ?? const [];
    await prefs.setStringList(key, [
      addr,
      value,
      for (var i = 0; i + 1 < saved.length && i < _mixersKept * 2; i += 2)
        if (saved[i] != addr) ...[saved[i], saved[i + 1]],
    ]);
  }

  static const _pluginsKey = 'openfader.recentPlugins';
  static const _pluginsKept = 8;

  /// The keys of the plugins added last, the newest first.
  List<String> get recentPlugins =>
      _prefs?.getStringList(_pluginsKey) ?? const [];

  Future<void> usedPlugin(String key) async {
    final prefs = await _store();
    final saved = prefs.getStringList(_pluginsKey) ?? const [];
    await prefs.setStringList(_pluginsKey, [
      key,
      ...saved.where((other) => other != key).take(_pluginsKept - 1),
    ]);
  }

  /// A mixer that was forgotten asks for the role again.
  Future<void> forgetLast(String addr) async {
    await setLastRole(addr, '');
    await setLastPage(addr, '');
  }

  /// The same mixer or computer has a new address.
  Future<void> moveLast(String before, String addr) async {
    if (lastRole(before) case final role when role.isNotEmpty) {
      await setLastRole(addr, role);
    }
    if (lastPage(before) case final page when page.isNotEmpty) {
      await setLastPage(addr, page);
    }
    await forgetLast(before);
  }

  Future<void> forgetAllLast() async {
    final prefs = await _store();
    await prefs.remove(_roleKey);
    await prefs.remove(_pageKey);
  }

  Future<void> setLastMixerAddr(String v) => _set('openfader.lastMixerAddr', v);
  Future<void> setAppearance(String v) {
    if (!_appearances.contains(v)) throw ArgumentError.value(v);
    return _set('openfader.appearance', v);
  }

  Future<void> setAccent(String v) {
    if (!_isAccent(v)) throw ArgumentError.value(v);
    return _set('openfader.accent', _allowedAccent(v));
  }

  Future<void> setInterfaceSize(String v) => _set('openfader.interfaceSize', v);
  Future<void> setKeepAwake(bool v) async {
    await _set(_keepAwakeKey, v);
    _applyWakeLock();
  }

  /// How long the levels take on a recall, in ms.
  int get recallFade => _read<int>('openfader.recallFade') ?? 400;
  Future<void> setRecallFade(int ms) => _set('openfader.recallFade', ms);

  bool get followSelection =>
      _read<bool>('openfader.followSelection') ?? false;
  Future<void> setMeterRate(int v) => _set('openfader.meterRate', v);
  Future<void> setSpectrumPeakHold(int v) =>
      _set('openfader.spectrumPeakHold', v);
  Future<void> setPeakHold(int v) => _set('openfader.peakHold', v);
  Future<void> setHoldClips(bool v) => _set('openfader.holdClips', v);
  Future<void> setLargeTargets(bool v) => _set('openfader.largeTargets', v);
  Future<void> setSelectOnFaderTouch(bool v) =>
      _set('openfader.selectOnFaderTouch', v);
  Future<void> setFollowLastSolo(bool v) => _set('openfader.followLastSolo', v);
  Future<void> setFollowSelection(bool v) =>
      _set('openfader.followSelection', v);
  Future<void> setNameTap(String action) => _set('openfader.nameTap', action);
  Future<void> setNameDoubleTap(String action) =>
      _set('openfader.nameDoubleTap', action);
  Future<void> setNameHold(String action) =>
      _set('openfader.nameHold', action);
  Future<void> setExclusiveSolo(String scope, bool v) =>
      _set('$_exclusiveSoloPrefix$scope', v);
  Future<void> setAutoBackup(bool v) => _set('openfader.autoBackup', v);

  void _applyWakeLock() => ScreenAwake.instance.allowed = keepAwake;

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
      'openfader.startupDest',
      'openfader.appearance',
      'openfader.accent',
      'openfader.highContrast',
      'openfader.interfaceSize',
      _keepAwakeKey,
      'openfader.meterRate',
      'openfader.peakHold',
      'openfader.spectrumPeakHold',
      'openfader.holdClips',
      'openfader.liveHelp',
      'openfader.largeTargets',
      'openfader.selectOnFaderTouch',
      'openfader.followLastSolo',
      'openfader.followSelection',
      'openfader.recallFade',
      'openfader.nameTap',
      'openfader.nameDoubleTap',
      'openfader.nameHold',
      ...p.getKeys().where((key) => key.startsWith(_exclusiveSoloPrefix)),
      'openfader.autoBackup',
      'openfader.autoUpdate',
      'desktop.closeToTray',
    ]) {
      if (p.containsKey(key)) await _remove(p, key);
    }
    _applyWakeLock();
    notifyListeners();
  }

  /// Delete every layer, view, saved layout and strip setting on this device.
  /// The previous layout stays, to go back to.
  Future<void> deleteLayouts() async {
    final p = await _store();
    Iterable<String> scopes(String key) => [
      for (final stored in p.getKeys())
        if (stored.startsWith('$key.')) stored.substring(key.length + 1),
    ];
    for (final scope in {
      ...setup.surfaces.keys,
      ...setup.pages.map((page) => page.scope).nonNulls,
      ...scopes(MixerScopes.setupsKey),
      ...scopes(MixerScopes.ownLayoutKey),
    }) {
      final present = _present(scope);
      final setups = layoutSetups(scope);
      if (autoBackup) {
        for (final setup in setups) {
          final file = setup.id == present.setup ? present.file : setup.file;
          if (file == null) continue;
          await _backUpLayout(scope, file, name: setup.name);
        }
      }
      if (_own(scope).now != null) {
        await _saveOwn(
          scope,
          null,
          OwnLayout(
            present.setup,
            present.file,
            setups: _hasSetups(scope) ? _setupsText(scope, setups) : null,
          ),
        );
      } else if (_own(scope).before != null) {
        await _saveOwn(scope, null, null);
      }
    }
    await _keepShared(null);
    for (final key in p.getKeys().where((key) =>
        key == MixerSetup.key ||
        key == MixerSetup.layersKey ||
        key == MixerSetup.stripKey ||
        key == MixerSetup.sizesKey ||
        key == 'openfader.activeLayerId' ||
        const [
          mixerSelectionPrefix,
          MixerSetup.viewsKey,
          MixerSetup.surfaceKey,
          MixerSetup.savedKey,
          MixerScopes.setupsKey,
        ].any((prefix) => key.startsWith('$prefix.')))) {
      await _remove(p, key);
    }
    _setup = null;
    _selections.clear();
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
              k != _accessLimitsKey,
        )) {
      await _remove(p, key);
    }

    await icons?.removeManagedImages();
    _scopes = MixerScopes(p);
    _setup = null;
    _selections.clear();
    channelIcons = ChannelIconRepository(p);
    await channelIcons!.initialize();
    _applyWakeLock();
    notifyListeners();
  }
}
