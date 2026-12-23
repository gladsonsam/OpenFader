import 'package:flutter/widgets.dart';
// Shell adapter: settings responsibility. The shell owns polling.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:share_plus/share_plus.dart';

import '../core/access_limits.dart';
import '../core/destination_controls.dart';
import '../core/layout_file_store.dart';
import '../core/plain_error.dart';
import '../core/talkback_gesture.dart';
import '../core/mixer_name.dart';
import '../core/setup_action.dart';
import '../core/stored_lan.dart';
import '../settings/backup.dart';
import '../settings/mixes.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import '../screens/settings.dart';
import 'store_adapter.dart';

class ShellSettingsStore extends ShellStoreAdapter implements SettingsStore {
  ShellSettingsStore(super.app) {
    _lastTalkbackMode = prefs.talkbackMode;
    prefs.addListener(_onSettingsPrefs);
    recents.addListener(forwardChange);
    mixes.addListener(forwardChange);
    recents.load();
    mixes.refresh();
  }

  /// Set by the shell, which has the mixer page.
  @override
  late final LayoutFileStore layouts;

  @override
  void dispose() {
    for (final gesture in _talkback.values) {
      gesture.dispose();
    }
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
  bool? get mixerSetupOpen =>
      !engine.connected || engine.clientPolicy?.waiting == true
      ? null
      : engine.clientPolicy?.allowsSharedChanges != false;
  @override
  String? get exclusiveSoloScope => app.exclusiveSoloScope;
  @override
  StoredLanStore get storedLan => app;
  @override
  SetupActionStore get setup => app;
  @override
  MixerNameStore get mixerName => app;
  @override
  List<DestinationControlVm> get mixerSetupControls =>
      List.unmodifiable(engine.destinationControls.where((row) =>
          // Monitor, talkback and oscillator have a page.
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
              : Future.value('Mixer setting unavailable or read-only.');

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
  Future<int> appStorageBytes() async =>
      await _mixes.storageBytes() +
      await app.processorPresetStorageBytes() +
      await app.localLibraryStorageBytes();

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
    await _mixes.deleteMix(mix);
    await _snapshotBackup();
    notifyListeners();
  }

  @override
  String? backupPartClosed(BackupPart part) => switch (part) {
        BackupPart.mixes => _mixes.unavailableReason,
        BackupPart.presets => null,
        BackupPart.layouts => layouts.unavailable,
        BackupPart.shows || BackupPart.snapshots =>
          app.libraryInBackup ? null : 'Not available now',
      };

  @override
  Set<BackupPart> get backupParts => {
        for (final part in BackupPart.values)
          if (backupPartClosed(part) == null) part,
      };

  @override
  Future<void> exportBackup() async {
    final parts = backupParts;
    await BackupFile(
      mixes: await _mixes.backupMixes(),
      library: parts.contains(BackupPart.shows)
          ? await app.readLocalLibrary()
          : null,
      layouts:
          parts.contains(BackupPart.layouts) ? layouts.backupSetups : const [],
      presets: await app.readPresets(),
    ).save();
  }

  @override
  Future<BackupFile?> pickBackup() => BackupFile.pick();

  @override
  Future<void> addBackup(BackupFile file, Set<BackupPart> parts) async {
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
          'Only a part was added. Import it again. ${plainError(error)}');
    } finally {
      notifyListeners();
    }
  }

  Future<void> _snapshotBackup() async {
    if (!prefs.autoBackup) return;
    try {
      await _mixes.snapshotBackup();
      await prefs.setBackupCreatedAt(DateTime.now().toIso8601String());
    } catch (error) {
      throw StateError(
          "The mix change was saved, but its automatic backup was not saved.");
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
        'largeTargets': prefs.largeTargets,
        'autoBackup': prefs.autoBackup,
      },
      'localMixCount': _mixes.mixes.length,
      'savedMixerCount': _recents.items.length,
    };
    final tmp = Directory.systemTemp;
    final file = File('${tmp.path}/open-fader-diagnostics.json');
    await file.writeAsString(jsonEncode(payload));
    final view = WidgetsBinding.instance.platformDispatcher.views.first;
    final size = view.physicalSize / view.devicePixelRatio;
    final result = await SharePlus.instance.share(ShareParams(
        files: [XFile(file.path)],
        subject: 'open-fader-diagnostics.json',
        sharePositionOrigin:
            Rect.fromLTWH(size.width / 2, size.height / 2, 1, 1)));
    if (result.status == ShareResultStatus.dismissed) {
      throw MixExportCancelled();
    }
    if (result.status != ShareResultStatus.success) {
      throw StateError(
          'The platform could not confirm the diagnostics export.');
    }
  }
}
