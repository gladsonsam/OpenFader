// Shell adapter: settings responsibility. The shell owns polling.
import 'dart:async';
import 'dart:convert';

import '../core/access_limits.dart';
import '../core/app_updates.dart';
import '../core/app_version.dart';
import '../core/destination_controls.dart';
import '../core/error_log.dart';
import '../core/layout_file_store.dart';
import '../core/plain_error.dart';
import '../core/talkback_gesture.dart';
import '../core/mixer_name.dart';
import '../core/setup_action.dart';
import '../core/stored_lan.dart';
import '../core/system_name.dart';
import '../core/prepared_show.dart';
import '../settings/backup.dart';
import '../settings/mixes.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import '../screens/settings.dart';
import 'store_adapter.dart';

class ShellSettingsStore extends ShellStoreAdapter implements SettingsStore {
  ShellSettingsStore(super.app, this.updates) {
    updates?.addListener(forwardChange);
    _lastTalkbackMode = prefs.talkbackMode;
    prefs.addListener(_onSettingsPrefs);
    recents.addListener(forwardChange);
    mixes.addListener(forwardChange);
    recents.load();
    mixes.refresh();
  }

  @override
  final AppUpdates? updates;

  /// Set by the shell, which has the mixer page.
  @override
  late final LayoutFileStore layouts;

  @override
  void dispose() {
    for (final gesture in _talkback.values) {
      gesture.dispose();
    }
    updates?.dispose();
    prefs.removeListener(_onSettingsPrefs);
    recents.removeListener(forwardChange);
    mixes.removeListener(forwardChange);
    super.dispose();
  }

  late TalkbackModePreference _lastTalkbackMode = prefs.talkbackMode;

  void _onSettingsPrefs() {
    final mode = prefs.talkbackMode;
    if (mode != _lastTalkbackMode) letGoTalkback();
    _lastTalkbackMode = mode;
    forwardChange();
  }

  final _talkback = <(String, String), TalkbackGestureController>{};
  final _gestureClock = Stopwatch()..start();

  TalkbackGestureController talkbackGesture(DestinationControlVm control) {
    final key = (control.target, control.id);
    return _talkback.putIfAbsent(
      key,
      () => TalkbackGestureController(
        session: () => engine.session,
        sessionActive: () => engine.connected && engine.capsReady,
        current: () {
          final rows = engine.destinationControls.where(
            (row) =>
                row.target == key.$1 && row.id == key.$2 && row.talkbackGesture,
          );
          return rows.length == 1 ? rows.single : null;
        },
        isCurrent: app.destinationControlIsCurrent,
        write: (row, value) async {
          await beforeTalk?.call(row.target);
          return app.setDestinationControlWithReceipt(row, value);
        },
        nowMilliseconds: () => _gestureClock.elapsedMilliseconds,
        changed: () => scheduleMicrotask(forwardChange),
        mayStayOn: (row) => app.followSwitch(
          row,
          again: () => _talkback[key]?.talks == true,
        ),
      ),
    );
  }

  /// Lets a change that is on its way arrive first.
  Future<void> Function(String target)? beforeTalk;

  bool talkbackBusy(String target) => _talkback.entries.any(
    (entry) =>
        entry.key.$1 == target && (entry.value.held || entry.value.busy),
  );

  /// Uses the shell's existing ticker; gesture surfaces own no timers.
  void pollTalkback() {
    for (final gesture in _talkback.values.toList(growable: false)) {
      gesture.poll();
    }
  }

  /// Also ends one that this device latched.
  void letGoTalkback() {
    for (final gesture in _talkback.values.toList(growable: false)) {
      gesture.letGo();
    }
  }

  void cancelTalkback() {
    for (final gesture in _talkback.values.toList(growable: false)) {
      gesture.cancel();
    }
  }

  @override
  AccessLimitsStore get accessLimits => app;

  @override
  bool get mixerConnected => engine.connected;
  @override
  bool get mixerChosen => engine.connected && !engine.noMixer;
  @override
  String get openMixerName => engine.driver == 'sim'
      ? 'Offline'
      : engine.shownLinkName;
  @override
  bool? get mixerSetupOpen =>
      !engine.connected || engine.clientPolicy?.waiting == true
      ? null
      : engine.clientPolicy?.allowsSharedChanges != false;
  @override
  String? get exclusiveSoloScope => app.exclusiveSoloScope;
  @override
  bool get liveHelpOffered => !mixerChosen || app.liveHelpOffered;
  @override
  StoredLanStore get storedLan => app;
  @override
  SetupActionStore get setup => app;
  @override
  MixerNameStore get mixerName => app;
  // --- the setup of a mixer that is away -------------------------------------

  KeptMixerSetup? _setup;
  Object? _setupFrom, _setupMixer, _setupEpoch;

  @override
  KeptMixerSetup? get keptMixerSetup => engine.connected ? null : _setup;

  @override
  void forwardChange() {
    if (!isDisposed) _keepSetup();
    super.forwardChange();
  }

  /// Keeps what the mixer said last. It takes back the values it no longer
  /// renews some time before the connection counts as lost.
  void _keepSetup() {
    if (!engine.connected) {
      // The user left this mixer.
      if (!prefs.reconnectArmed) _setup = _setupFrom = null;
      return;
    }
    final from = (
      engine.destinationControls,
      engine.setupActions,
      engine.loadProgress?.finished,
      app.currentMixerName,
      app.mixerNameOffered,
      app.lanOffered,
    );
    if (from == _setupFrom) return;
    _setupFrom = from;
    final mixer = (engine.driver, engine.linkIp), epoch = engine.syncEpoch;
    final before =
        _setupMixer == mixer &&
            (_setupEpoch == epoch || engine.loadProgress?.finished != true)
        ? _setup
        : null;
    if (before == null || engine.loadProgress?.finished == true) {
      _setupEpoch = epoch;
    }
    _setupMixer = mixer;
    final rows = _setupRows;
    final known = {
      for (final row in before?.controls ?? const <DestinationControlVm>[])
        if (row.valueLabel != null) (row.target, row.surface, row.id): row,
    };
    _setup = KeptMixerSetup(
      name: openMixerName,
      model: engine.shownModel,
      renames: app.mixerNameOffered,
      lan: app.lanOffered,
      controls: List.unmodifiable(
        rows.isEmpty && before != null
            ? before.controls
            : [
                for (final row in rows)
                  row.valueLabel != null
                      ? row
                      : known[(row.target, row.surface, row.id)] ?? row,
              ],
      ),
      actions: engine.setupActions.isEmpty && before != null
          ? before.actions
          : engine.setupActions,
    );
  }

  @override
  List<DestinationControlVm> get mixerSetupControls =>
      _setup?.controls ?? List.unmodifiable(_setupRows);

  Iterable<DestinationControlVm> get _setupRows =>
      (engine.destinationControls.where((row) =>
          // Monitor, talkback, oscillator and player have a page.
          row.surface == 'global' && !engine.monitorPage.holds(row) ||
          row.surface == 'automix_settings' ||
          row.surface == 'bus_link_state' ||
          row.surface == 'bus_link' ||
          row.surface == 'output_link' ||
          row.surface == 'link_policy_state' ||
          row.surface == 'link_policy' ||
          row.surface == 'usb_interface' ||
          row.surface == 'safe_levels' ||
          row.surface == 'autosave' ||
          row.surface == 'clock_rate' ||
          row.surface == 'midi_setup' ||
          row.surface == 'mute_behavior'));
  @override
  int get controlAccessEpoch => app.controlAccessEpoch;
  @override
  bool mixerSetupControlIsCurrent(DestinationControlVm control) {
    if (control.surface == 'bus_link_state' ||
        control.surface == 'link_policy_state' ||
        !app.destinationControlIsCurrent(control)) {
      return false;
    }
    if (control.surface == 'mute_behavior') {
      final block = engine.destinationControls.where((row) =>
          row.target == control.target && row.surface == control.surface);
      return block.length == 2 && block.every(app.destinationControlIsCurrent);
    }
    return true;
  }
  @override
  Future<String?> setMixerSetupControl(
          DestinationControlVm control, double value) =>
      control.surface == 'clock_rate' &&
              value != control.value &&
              engine.mainMuted != true
          ? Future.value('Mute Main LR before changing clock rate.')
          : mixerSetupControlIsCurrent(control)
              ? app.setDestinationControl(control, value)
              : Future.value('This cannot be changed now.');

  @override
  PrefsService get prefs => PrefsService.instance;

  final RecentMixers _recents = RecentMixers.instance;

  @override
  RecentMixers get recents {
    RecentMixers.ensureLoaded();
    return _recents;
  }

  final LocalMixStore _mixes = LocalMixStore();

  @override
  LocalMixStore get mixes => _mixes;

  @override
  Future<int> cacheBytes() => _mixes.cacheBytes();

  @override
  Future<String?> importMix() async {
    final err = await _mixes.importMix();
    if (err == null) {
      await _snapshotBackup();
      notifyListeners();
    }
    return err;
  }

  @override
  Future<void> exportMix(LocalMix mix) => _mixes.exportMix(mix);

  @override
  Future<void> deleteMix(LocalMix mix) async {
    // While it is still there, so that the backup has it.
    await _snapshotBackup(
        'Nothing was deleted: the automatic backup could not be saved.');
    await _mixes.deleteMix(mix);
    notifyListeners();
  }

  @override
  String? backupPartClosed(BackupPart part) => switch (part) {
        BackupPart.mixes => _mixes.unavailableReason,
        BackupPart.presets => null,
        BackupPart.layouts => layouts.unavailable,
        BackupPart.shows || BackupPart.snapshots =>
          app.libraryInBackup ? null : 'Not available now',
        BackupPart.prepared =>
          app.preparedInBackup ? null : 'Not available now',
      };

  @override
  Set<BackupPart> get backupParts => {
        for (final part in BackupPart.values)
          if (backupPartClosed(part) == null) part,
      };

  bool _backupBusy = false;

  /// One at a time. A second tap would add everything twice, or ask twice
  /// where to save.
  Future<T> _alone<T>(Future<T> Function() run) async {
    if (_backupBusy) throw StateError('Wait until the last backup is done.');
    _backupBusy = true;
    try {
      return await run();
    } finally {
      _backupBusy = false;
    }
  }

  @override
  Future<List<String>> exportBackup() async {
    final (file, left) = await _alone(() async {
      final parts = backupParts;
      final (:mixes, :damaged) = await _mixes.backupMixes();
      final presets = await app.readPresets();
      final file = BackupFile(
        mixes: mixes,
        library: parts.contains(BackupPart.shows)
            ? await app.readLocalLibrary()
            : null,
        prepared: parts.contains(BackupPart.prepared)
            ? await app.readPrepared()
            : const [],
        layouts: parts.contains(BackupPart.layouts)
            ? layouts.backupSetups
            : const [],
        presets: presets.presets,
      );
      return (
        file,
        [
          for (final part in BackupPart.values)
            if (!parts.contains(part)) part.label.toLowerCase(),
          for (final name in damaged) 'the damaged $name',
          ...presets.damaged,
        ],
      );
    });
    await file.save();
    return left;
  }

  @override
  Future<BackupFile?> pickBackup() => BackupFile.pick();

  @override
  Future<PreparedMeeting> meetPrepared(BackupFile file) async =>
      file.prepared.isEmpty || !app.preparedInBackup
          ? const PreparedMeeting()
          : await app.meetPrepared(file.prepared);

  @override
  Future<void> addBackup(
    BackupFile file,
    Set<BackupPart> parts, {
    Set<PreparedCopy> replacing = const {},
  }) =>
      _alone(() => _addBackup(file, parts, replacing));

  Future<void> _addBackup(BackupFile file, Set<BackupPart> parts,
      Set<PreparedCopy> replacing) async {
    for (final part in parts) {
      if (backupPartClosed(part) case final reason?) {
        throw StateError('${part.label}: $reason. Nothing was changed.');
      }
    }
    final presets = parts.contains(BackupPart.presets);
    if (presets) await app.addPresets(file.presets, check: true);
    // The engine takes all of it or nothing, so it goes first.
    if (file.libraryOf(parts) case final library?) {
      await app.addToLocalLibrary(library);
    }
    try {
      if (parts.contains(BackupPart.prepared)) {
        await app.restorePrepared(file.prepared, replacing: replacing);
      }
      if (presets) await app.addPresets(file.presets);
      if (parts.contains(BackupPart.layouts)) {
        await layouts.addSetups(file.layouts);
      }
      if (parts.contains(BackupPart.mixes)) {
        await _mixes.addMixes(file.mixes);
        await _snapshotBackup();
      }
    } catch (error) {
      // What is there already is left out, so trying again is safe.
      throw StateError(
          'Only a part was added. Import it again. ${plainError(error, fallback: '')}'
              .trim());
    } finally {
      notifyListeners();
    }
  }

  Future<void> _snapshotBackup([
    String otherwise =
        'The mix was saved, but the automatic backup was not.',
  ]) async {
    if (!prefs.autoBackup) return;
    try {
      await _mixes.snapshotBackup();
    } catch (error) {
      throw StateError(failed(otherwise, error));
    }
  }

  @override
  Future<void> clearCache() async {
    await _mixes.clearCache();
    notifyListeners();
  }

  @override
  Future<void> forgetMixers() async {
    await app.forgetSavedMixers();
    await _recents.clear();
    notifyListeners();
  }

  @override
  Future<void> resetPrefs() async {
    await prefs.resetToDefaults();
    notifyListeners();
  }

  @override
  Future<void> deleteLayouts() async {
    await prefs.deleteLayouts();
    notifyListeners();
  }

  @override
  Future<void> deleteMixes() async {
    await _mixes.deleteAll();
    notifyListeners();
  }

  @override
  Future<void> fullReset() async {
    await PrefsService.ensureInitialized();
    prefs.requireAccessEditable();
    await app.resetLocalLibraryThen(() async {
      await app.forgetSavedMixers();
      await app.clearProcessorPresets();
      await app.clearMonitorPresets();
      await app.clearMixDraft();
      await _mixes.deleteAll();
      await _mixes.clearCache();
      await _recents.clear();
      await prefs.clearAll();
      notifyListeners();
    });
  }

  @override
  Future<void> exportDiagnostics() async {
    final payload = {
      'app': 'OpenFader',
      'appVersion': appVersion,
      // The engine can run on another computer.
      'engineVersion':
          engine.engineVersion.isEmpty ? 'unknown' : engine.engineVersion,
      'system': systemName(),
      'generatedAt': DateTime.now().toIso8601String(),
      'preferences': {
        'autoFind': prefs.autoFind,
        'reconnectLast': prefs.reconnectLast,
        'reconnectArmed': prefs.reconnectArmed,
        'startupDest': prefs.startupDest,
        'interfaceSize': prefs.interfaceSize,
        'keepAwake': prefs.keepAwake,
        'meterRate': prefs.meterRate,
        'peakHold': prefs.peakHold,
        'spectrumPeakHold': prefs.spectrumPeakHold,
        'holdClips': prefs.holdClips,
        'liveHelp': prefs.liveHelp,
        'largeTargets': prefs.largeTargets,
        'autoBackup': prefs.autoBackup,
      },
      'localMixCount': _mixes.mixes.length,
      'savedMixerCount': _recents.items.length,
      'errors': ErrorLog.entries,
    };
    await LocalMixStore.exportFile(
        'Save diagnostics',
        'open-fader-diagnostics.json',
        utf8.encode(jsonEncode(payload)));
  }
}
