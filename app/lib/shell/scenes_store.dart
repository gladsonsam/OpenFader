import 'dart:async';
import 'dart:convert' show jsonEncode;

// Shell adapter: scenes responsibility. The shell owns polling.
import '../engine.dart';
import '../core/layer_action.dart';
import '../core/scenes_store.dart';
import '../mixer/custom_buttons.dart';
import '../settings/prefs.dart';
import '../state/app_store.dart' show SceneInputRecall;
import 'store_adapter.dart';
import 'native_library_store.dart';

class ShellScenesStore extends ShellStoreAdapter with ShellNativeLibrary implements ScenesStore {
  ShellScenesStore(super.app) {
    app.addListener(_settle);
    app.onRecallEnded = (scene, muted) {
      // The own recall tells about itself.
      if (_recallNotice?.pending == true) return;
      _tell('Recall of $scene stopped${_muted(muted)} · Check levels and routing.');
    };
  }

  String _muted(List<int> strips) =>
      strips.isEmpty ? '' : ' · Still muted: ${_names(strips)}';

  String? _show;
  bool _busy = false;
  int _runId = 0;
  int _surfaceRevision = 0;
  LocalRecallNotice? _recallNotice;
  Object? _noticeOwner;

  /// The mixer that the notice is about.
  ({String driver, String address})? _noticeOn;

  /// The last scene of each show that was recalled here, and its place, for
  /// when it is no longer in the show. Another mixer starts again.
  final _reached = <String, ({String name, int index})>{};
  ({String driver, String address})? _reachedOn;
  Object? _pendingContext;

  Object get _mixer => (engine.session, engine.syncEpoch, engine.driver,
      engine.clientId, app.controlAccessEpoch);
  Object get _context => (engine.session, _show);
  bool get _canRun => !isDisposed && !_busy && !nativeBusy && online && app.libraryWritable;

  @override
  String placeOf(String key) => engine.placeOfKey(key);
  @override
  Object get actionContext => (
        _context,
        _runId,
        _surfaceRevision,
        engine.clientId,
        engine.syncEpoch,
        engine.driver,
        engine.linkIp,
        app.libraryGeneration,
        app.controlAccessEpoch,
        show,
        engine.localLibrary?.revision,
        engine.localLibrary?.guardedRecall,
        engine.localLibrary?.deleteEmptyShow,
        engine.clientPolicy?.allowRecall,
        engine.scenes,
        engine.shows
      );

  @override
  bool validateActionContext(Object captured) {
    if (isDisposed) return false;
    if (!_canRun || captured != actionContext) {
      _tell('Selection or library changed. Choose the scene again.');
      return false;
    }
    return true;
  }

  @override
  bool get busy => _busy || nativeBusy || app.libraryResetting || app.libraryActive;

  /// What was there before its permissions or the library went for a moment.
  bool _offered = true, _recallOffered = true, _fades = false;
  List<ProtectedStrip> _protectable = const [];

  // What can be done keeps its place while it cannot be used, as during a
  // recall. Only a lasting limit takes it away.
  @override
  bool get showLibraryActions {
    final policy = engine.clientPolicy;
    if (policy?.waiting == true) return _offered;
    return _offered = policy?.allowsSharedChanges != false &&
        app.blockedAccess.isEmpty &&
        engine.localLibrary?.status != LocalLibraryHealth.error;
  }

  @override
  bool get showRecall {
    final policy = engine.clientPolicy;
    if (policy?.waiting != true) _recallOffered = policy?.allowRecall != false;
    return showLibraryActions && _recallOffered;
  }

  @override
  String? get heldReason {
    if (busy) return 'Wait until this is done';
    if (engine.clientPolicy?.waiting == true) return 'Loading access';
    if (!engine.connected) return 'The mixer is not connected';
    if (app.libraryPending) return 'The last change is not confirmed yet';
    return switch (engine.localLibrary?.status) {
      null => 'The library is not read yet',
      LocalLibraryHealth.uncertain => 'The last change is not confirmed yet',
      _ => null,
    };
  }

  @override
  String? get libraryProblem {
    final library = engine.localLibrary;
    if (library?.status != LocalLibraryHealth.error) return null;
    final error = library?.error ?? '';
    // An older engine names the file instead.
    return error.isEmpty || error.startsWith('local library')
        ? 'The file with shows could not be read'
        : error;
  }

  /// A lasting limit. What passes is in [heldReason], as a line here would
  /// move the rows under it.
  @override
  String? get libraryDescription {
    if (engine.clientPolicy?.waiting == true) return null;
    if (engine.clientPolicy?.allowsSharedChanges == false) {
      return 'View only';
    }
    if (app.blockedAccess.isNotEmpty) return 'View only · Access limits';
    final library = engine.localLibrary;
    if (library?.status == LocalLibraryHealth.error) {
      return 'Read only';
    }
    return library?.mode == LocalLibraryMode.memory
        ? 'Not saved after the app closes.'
        : null;
  }

  @override
  LocalRecallNotice? get recallNotice {
    final notice = _recallNotice;
    if (notice == null || _noticeOwner == _mixer) return notice;
    // What went wrong is still true when the connection is back.
    return notice.warning && !notice.pending && _noticeStillFits ? notice : null;
  }

  bool get _noticeStillFits {
    final on = _noticeOn;
    if (on == null || on.driver.isEmpty) return false;
    if (!engine.connected || engine.driver.isEmpty) return true;
    return engine.driver == on.driver &&
        (engine.linkIp.isEmpty || on.address.isEmpty || engine.linkIp == on.address);
  }

  @override
  void dismissRecallNotice() {
    if (isDisposed || recallNotice?.pending != false) return;
    _recallNotice = null;
    notifyListeners();
  }

  /// The screen goes out of sight. What was opened there to be confirmed has to
  /// be opened again. A recall that runs goes on: half a scene is worse than
  /// either.
  void closeReviews() {
    if (isDisposed) return;
    _surfaceRevision++;
    notifyListeners();
  }

  static const _noticeTime = Duration(seconds: 5);
  Timer? _noticeEnd;

  /// The outcome in the bar at the top. It leaves by itself when all went
  /// well. What went wrong stays until it is closed.
  void _tell(String message, {bool warning = true}) {
    _noticeEnd?.cancel();
    // The outcome of a recall is about the mixer where it began.
    if (_recallNotice?.pending != true) {
      _noticeOn = (driver: engine.driver, address: engine.linkIp);
    }
    _noticeOwner = _mixer;
    _recallNotice = (text: message, pending: false, warning: warning);
    if (!warning) {
      _noticeEnd = Timer(_noticeTime, dismissRecallNotice);
    }
    if (!isDisposed) notifyListeners();
  }

  void _finish(String message, {bool warning = true}) {
    _runId++;
    _busy = false;
    _pendingContext = null;
    if (_recallNotice?.pending == true && _noticeOwner != _mixer) {
      message = 'The last recall was not confirmed. Check the mixer.';
      warning = true;
    }
    _tell(message, warning: warning);
  }

  void _settle() {
    _followShows();
    if (isDisposed || !_busy) return;
    if (!engine.connected || _pendingContext != _context) {
      app.cancelLocalLibraryOperations(this,
          'The connection or the choice changed. Check the list.');
      _finish(_recallNotice?.pending == true
          ? 'Recall unconfirmed · Check the mixer.'
          : 'Scene change unconfirmed · Check the library.');
    }
  }

  void _followShows() {
    if (_reached.isEmpty) return;
    // A lost connection to the same mixer keeps its place in the show.
    if (engine.connected &&
        engine.driver.isNotEmpty &&
        (engine.driver != _reachedOn?.driver ||
            engine.linkIp.isNotEmpty && engine.linkIp != _reachedOn?.address)) {
      _reached.clear();
      return;
    }
    for (final show in [..._reached.keys]) {
      final at = engine.shows[show]?.indexOf(_reached[show]!.name) ?? -1;
      if (at >= 0) _reached[show] = (name: _reached[show]!.name, index: at);
    }
  }

  /// The scene [by] places from the last one of the open show.
  String? _step(int by) {
    final scenes = showScenes, last = _reached[show];
    if (last == null) return by > 0 ? scenes.firstOrNull : null;
    final at = scenes.indexOf(last.name);
    // The scene after a deleted one has taken its place.
    final to = at < 0 && by > 0 ? last.index : (at < 0 ? last.index : at) + by;
    return to < 0 || to >= scenes.length ? null : scenes[to];
  }

  @override
  String? get lastScene {
    final name = _reached[show]?.name;
    return showScenes.contains(name) ? name : null;
  }

  @override
  String? get nextScene => _step(1);

  @override
  String? get previousScene => _step(-1);

  Future<void> _mutate(LocalLibraryAction action) async {
    if (!_canRun) return;
    final revision = engine.localLibrary!.revision;
    final run = ++_runId;
    _busy = true;
    _pendingContext = _context;
    notifyListeners();
    final result = await app.mutateLocalLibrary(action,
        expectedRevision: revision, owner: this);
    if (!isDisposed && run == _runId) {
      _finish(result.committed && result.result?.mode == LocalLibraryMode.memory
          ? 'Kept until the app closes.'
          : result.message, warning: !result.committed);
    }
  }

  /// Returns what went wrong.
  Future<String?> _recall(String name, {int? number, String? show}) async {
    if (!_canRun || fullRecallUnavailable != null) return 'Not possible now';
    final scene = LocalRecallTarget(engine.localLibrary!.revision, name,
        number: number, show: show);
    final target = number == null
        ? sceneTarget(name, show)
        : 'Snapshot ${number.toString().padLeft(3, '0')}';
    final run = ++_runId;
    final captured = actionContext;
    bool current() => !isDisposed && run == _runId && !nativeBusy &&
        captured == actionContext;
    _busy = true;
    _pendingContext = _context;
    _noticeEnd?.cancel();
    _noticeOwner = _mixer;
    _noticeOn = (driver: engine.driver, address: engine.linkIp);
    _recallNotice = (text: 'Recalling $target…', pending: true, warning: false);
    notifyListeners();
    try {
      final result = await app.requestLocalLibraryRecall(scene, this, current,
          // A host without the choice takes its usual time.
          fadeMs: fadeMs == usualFade ? null : fadeMs);
      if (!isDisposed && run == _runId) {
        final locks = switch (result.overrides) {
          0 => '',
          1 => ' · 1 lock overridden',
          final n => ' · $n locks overridden',
        };
        final skipped = result.skipped.isEmpty
            ? ''
            : ' · Left out: ${result.skipped.join(', ')}';
        final kept = switch (result.kept) {
          0 => '',
          1 => ' · 1 level kept as moved',
          final n => ' · $n levels kept as moved',
        };
        final off = result.missed.isEmpty
            ? ''
            : ' · Not at the saved level: ${_names(result.missed)}';
        final missed = !result.unchecked
            ? off
            : off.isEmpty
            ? ' · Levels could not be checked'
            : '$off · Others could not be checked';
        final wrong = result.wrong.isEmpty
            ? ''
            : ' · Not as saved: ${_settings(result.wrong)}';
        _finish(switch (result.status) {
          LocalRecallStatus.success =>
            '$target · Recall sent$missed$wrong$kept$locks$skipped',
          LocalRecallStatus.refused => 'Not recalled · ${result.message}',
          LocalRecallStatus.partial =>
            'Partial recall${_muted(result.missed)} · Check levels and routing.',
          LocalRecallStatus.unconfirmed => 'Recall unconfirmed · Check the mixer.',
        }, warning: result.status != LocalRecallStatus.success ||
            result.overrides > 0 || result.skipped.isNotEmpty ||
            result.missed.isNotEmpty || result.unchecked ||
            result.wrong.isNotEmpty);
        if (result.status == LocalRecallStatus.success) {
          if (show != null) {
            _reachedOn = (driver: engine.driver, address: engine.linkIp);
            _reached[show] = (
              name: name,
              index: engine.shows[show]?.indexOf(name) ?? 0,
            );
            notifyListeners();
          }
          return null;
        }
      }
    } catch (_) {
      if (!isDisposed && run == _runId) {
        _finish('Recall unconfirmed. Check the mixer.');
      }
    }
    return 'The recall is not complete';
  }

  /// The first few of these settings with their strips.
  String _settings(List<SettingLeft> settings) {
    const most = 3;
    final names = settings.take(most).map((setting) {
      final strip = engine.strips
          .where((s) => s.ch == setting.strip)
          .firstOrNull;
      final name = app.settingName(setting.field);
      return strip == null
          ? name
          : '${app.stripTitle(strip)}: $name';
    }).join(', ');
    return settings.length <= most
        ? names
        : '$names and ${settings.length - most} more';
  }

  /// The first few of these strips by name.
  String _names(List<int> strips) {
    const most = 4;
    final names = [
      for (final strip in engine.strips)
        if (strips.contains(strip.ch)) app.stripTitle(strip),
    ];
    return names.length <= most
        ? names.join(', ')
        : '${names.take(most).join(', ')} and ${names.length - most} more';
  }

  List<ProtectedStrip> _strips(Set<String> chosen) {
    final done = <int>{};
    final rows = <ProtectedStrip>[];
    for (final strip in engine.strips) {
      if (!engine.hasConnector(strip.ch) || !done.add(strip.ch)) continue;
      final pair = engine.params[strip.ch]?['link'] == true
          ? engine.stereoPairs.where((p) => p.contains(strip.ch)).firstOrNull
          : null;
      // The two of a linked pair cannot be kept apart.
      final unit = [
        strip,
        if (pair != null)
          for (final other in engine.strips)
            if (pair.contains(other.ch) && done.add(other.ch)) other,
      ];
      rows.add((
        keys: [for (final member in unit) member.key],
        label: unit.map(app.stripTitle).join(' + '),
        chosen: unit.any((member) => chosen.contains(member.key)),
      ));
    }
    return rows;
  }

  @override
  List<ProtectedStrip> get protectable {
    final library = engine.localLibrary;
    if (library != null && engine.connected && engine.strips.isNotEmpty) {
      _protectable = library.protect
          ? _strips(engine.protectedStrips[show] ?? const {})
          : const [];
    }
    return _protectable;
  }

  @override
  int protectedIn(String show) {
    final keys = engine.protectedStrips[show];
    if (keys == null || keys.isEmpty) return 0;
    final chosen = {
      for (final strip in engine.strips)
        if (keys.contains(strip.key) && engine.hasConnector(strip.ch)) strip.ch,
    };
    // A linked pair counts once.
    final pairs = engine.stereoPairs.where((pair) =>
        pair.every(chosen.contains) && engine.params[pair.first]?['link'] == true);
    return chosen.length - pairs.length;
  }

  @override
  Object? get protectedShow => switch (show) {
        final name? => (name: name, mixer: _mixer),
        null => null,
      };

  @override
  void protect(Map<String, bool> changes, Object show) {
    if (isDisposed || show is! ({String name, Object mixer})) return;
    if (show.mixer != _mixer) {
      return _tell('The connection changed. Nothing was saved.');
    }
    if (!engine.shows.containsKey(show.name)) {
      return _tell('“${show.name}” is gone. Nothing was saved.');
    }
    if (!_canRun) return _tell('The library is busy. Nothing was saved.');
    final before = engine.protectedStrips[show.name] ?? const <String>{};
    final keys = {
      ...before.where((key) => changes[key] != false),
      for (final MapEntry(:key, value: on) in changes.entries)
        if (on) key,
    };
    if (keys.length == before.length && keys.containsAll(before)) return;
    final here = {for (final strip in engine.strips) strip.key};
    unawaited(_mutate(
        LocalLibraryAction.protect(show.name, [
          for (final strip in engine.strips)
            if (keys.contains(strip.key)) strip.key,
          // Those of another mixer stay in the show.
          for (final key in keys)
            if (!here.contains(key)) key,
        ])));
  }

  @override
  void dispose() {
    _runId++;
    _noticeEnd?.cancel();
    app.cancelLocalLibraryOperations(this, 'The scenes screen was closed.');
    app.removeListener(_settle);
    app.onRecallEnded = null;
    super.dispose();
  }

  @override
  List<SceneEntryVm> get entries => [
        for (final s in engine.scenes)
          SceneEntryVm(number: s.number, name: s.name, current: s.current),
      ];

  @override
  NativeSnapshotsVm get nativeSnapshots => engine.nativeSnapshots;

  @override
  List<String> get shows => engine.shows.keys.toList();

  @override
  List<String> get showScenes => engine.shows[show] ?? const [];

  @override
  bool get showOrderSupported => engine.localLibrary?.moveNamed == true;

  @override
  bool get canDeleteEmptyShow {
    final selected = show;
    return _canRun && engine.localLibrary?.deleteEmptyShow == true &&
        selected != null && selected.trim().isNotEmpty &&
        selected.trim() == selected && engine.shows[selected]?.isEmpty == true;
  }

  @override
  void deleteEmptyShow(String name, Object captured) {
    if (!validateActionContext(captured) || name != show || !canDeleteEmptyShow) {
      return;
    }
    unawaited(_mutate(LocalLibraryAction.deleteEmptyShow(name)));
  }

  @override
  String? get show => engine.shows.containsKey(_show)
      ? _show
      : engine.shows.keys.firstOrNull;

  // Each shows event already includes all scene names. Switching between
  // these lists neither queries the mixer nor grants permission to recall.
  @override
  bool get canBrowseShows => !isDisposed && !busy &&
      app.blockedAccess.isEmpty && engine.clientPolicy?.waiting != true &&
      engine.shows.isNotEmpty;

  @override
  bool get online => engine.connected && app.libraryWritable;
  @override
  bool get canRecall => online && engine.clientPolicy?.allowRecall != false;

  @override
  String? get fullRecallUnavailable {
    if (!canRecall) return 'Restricted';
    if (engine.localLibrary?.guardedRecall != true) return 'Update computer';
    if (engine.syncEpoch == null || engine.driver.isEmpty) return 'The mixer is still being read';
    return null;
  }

  // An older host does not say what it can do.
  @override
  int? get fadeMs {
    if (engine.functions case final functions?) {
      _fades = functions.contains('scene_fade');
    } else if (engine.connected && engine.capsReady) {
      _fades = false;
    }
    if (!_fades) return null;
    final chosen = PrefsService.instance.recallFade;
    return recallFades.any((fade) => fade.$1 == chosen) ? chosen : usualFade;
  }

  @override
  void setFade(int ms) {
    if (isDisposed || _busy) return;
    unawaited(PrefsService.instance.setRecallFade(ms).then((_) {
      if (!isDisposed) notifyListeners();
    }));
  }

  @override
  bool get canStopRecall => !isDisposed && _busy && app.canStopLocalRecall(this);

  @override
  void stopRecall() {
    if (!canStopRecall) return;
    _recallNotice = (text: 'Stopping recall…', pending: true, warning: false);
    app.stopLocalRecall(this);
  }

  @override
  bool get selectiveRecallOffered => engine.offers('scene_controls');

  @override
  Future<SceneRecallMenu> sceneControls(String name, Object captured, {int? number}) {
    bool current() => _canRun && canRecall && captured == actionContext &&
        (number == null
            ? showScenes.contains(name)
            : entries.any((s) => s.number == number && s.name == name));
    if (!current()) {
      return Future.value(const SceneRecallMenu.disabled('Scene changed.'));
    }
    return app.inspectSceneControls(
        name: name,
        number: number,
        show: number == null ? show : null,
        visible: current);
  }

  // The 001..999 range is the OpenFader engine library, not native mixer capacity.

  int? _freeSlot() {
    final used = {for (final s in engine.scenes) s.number};
    for (var n = 1; n <= 999; n++) {
      if (!used.contains(n)) return n;
    }
    return null;
  }

  @override
  void save(String name) {
    if (!_canRun || name.trim().isEmpty) return;
    final slot = _freeSlot();
    if (slot == null) {
      _tell('All 999 snapshots are used. Delete one, then save again.');
      return;
    }
    name = name.trim();
    unawaited(_mutate(LocalLibraryAction.save(slot, name)));
  }

  @override
  void recall(int number) {
    final entry = engine.scenes.where((s) => s.number == number).singleOrNull;
    if (entry != null) unawaited(_recall(entry.name, number: number));
  }

  @override
  void rename(int number, String name) {
    name = name.trim();
    if (name.isEmpty || !engine.scenes.any((s) => s.number == number)) return;
    unawaited(_mutate(LocalLibraryAction.rename(number, name)));
  }

  @override
  void remove(int number) {
    if (!engine.scenes.any((s) => s.number == number)) return;
    unawaited(_mutate(LocalLibraryAction.delete(number)));
  }

  @override
  void clearAll() {
    if (engine.scenes.isEmpty) return;
    unawaited(_mutate(const LocalLibraryAction.clearNumbered()));
  }

  @override
  void selectShow(String show, Object captured) {
    if (!canBrowseShows || captured != actionContext ||
        !engine.shows.containsKey(show)) {
      return;
    }
    _show = show;
    notifyListeners();
  }

  @override
  bool captureWillOverwrite(String name, {required String inShow}) =>
      engine.shows[inShow]?.contains(name) ?? false;

  @override
  void captureShow(String name, {required String inShow}) {
    name = name.trim();
    if (!_canRun || name.isEmpty || inShow.isEmpty) return;
    _show = inShow;
    unawaited(_mutate(LocalLibraryAction.capture(inShow, name)));
  }

  @override
  void recallShow(String name) {
    if (show case final selected?) unawaited(_recallFrom(selected, name));
  }

  Future<String?> _recallFrom(String show, String name) async {
    if (!(engine.shows[show]?.contains(name) ?? false)) {
      return 'No longer in the library';
    }
    return _recall(name, show: show);
  }

  /// The scenes and snapshots a button can recall, after the same question.
  List<ButtonTarget> get buttonTargets {
    final reason = app.blockedAccess.isNotEmpty || !canRecall
        ? 'Limited for you'
        : busy
        ? 'Busy with the last change'
        : fullRecallUnavailable;
    ButtonTarget target(
      ButtonKind kind,
      String key,
      String name,
      String asked,
      Future<String?> Function() recall, {
      String? show,
      String? label,
    }) {
      final captured = actionContext;
      Future<String?>? recalled;
      return ButtonTarget(
        kind,
        key,
        label ?? name,
        label: label,
        place: label == null ? null : name,
        reason: reason,
        result: () => recalled ?? Future.value('Mixer or scene changed'),
        review: (
          title: recallTitle(asked),
          detail: recallNote(show),
          action: recallLabel,
          confirm: () {
            if (validateActionContext(captured)) recalled = recall();
          },
        ),
      );
    }

    final open = show;
    ButtonTarget step(String key, String label, String end, String? name) =>
        open == null || name == null
        ? ButtonTarget(ButtonKind.sceneStep, key, label,
            label: label, place: end, reason: '$end of ${open ?? 'the show'}')
        : target(ButtonKind.sceneStep, key, name, sceneTarget(name, open),
            () => _recallFrom(open, name), show: open, label: label);

    return [
      if (showScenes.isNotEmpty) ...[
        step(stepPrevious, 'Previous scene', 'Start', previousScene),
        step(stepNext, 'Next scene', 'End', nextScene),
      ],
      for (final entry in entries)
        target(
          ButtonKind.snapshot,
          '${entry.number}',
          entry.name,
          snapshotTarget(entry.number, entry.name),
          () => _recall(entry.name, number: entry.number),
        ),
      for (final MapEntry(key: show, value: scenes) in engine.shows.entries)
        for (final name in scenes)
          target(
            ButtonKind.scene,
            jsonEncode([show, name]),
            name,
            sceneTarget(name, show),
            () => _recallFrom(show, name),
            show: show,
          ),
    ];
  }

  @override
  void moveScene(String name, int index, Object captured) {
    if (!validateActionContext(captured) || !showOrderSupported) return;
    final selected = show;
    final order = showScenes;
    final from = order.indexOf(name);
    if (selected == null ||
        selected.trim().isEmpty ||
        order.any((scene) => scene.trim().isEmpty) ||
        order.toSet().length != order.length ||
        from < 0 ||
        index < 0 ||
        index >= order.length ||
        from == index) {
      return;
    }
    unawaited(_mutate(LocalLibraryAction.moveNamed(selected, order, from, index)));
  }

  @override
  void deleteShow(String name) {
    final selected = show;
    if (selected == null ||
        !(engine.shows[selected]?.contains(name) ?? false)) {
      return;
    }
    unawaited(_mutate(LocalLibraryAction.deleteNamed(selected, name)));
  }
}
