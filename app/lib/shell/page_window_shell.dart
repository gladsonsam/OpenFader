/// A window of its own with one page of the mixer.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../boot/boot_controller.dart';
import '../boot/launch_screen.dart';
import '../core/app_window.dart';
import '../core/held_pointers.dart';
import '../core/in_sight.dart';
import '../core/screen_awake.dart';
import '../desktop/page_windows.dart';
import '../mixer/components/bar_keys.dart';
import '../mixer/components/meter.dart';
import '../mixer/components/toolbar.dart';
import '../mixer/controller.dart';
import '../mixer/page.dart';
import '../mixer/shared_selection.dart';
import '../mixer/surface_layout.dart' show BarItem;
import '../screens/scenes.dart' show SceneRecallBar;
import '../settings/prefs.dart';
import '../state/app_store.dart';
import '../ui/console.dart';
import '../widgets/native_library.dart' show snapshotStepShortcut;
import 'button_targets.dart';
import 'closed_keys.dart';
import 'control_notices.dart';
import 'fx_store.dart';
import 'held_page.dart';
import 'scenes_store.dart';
import 'shell.dart';
import 'undo_keys.dart';

/// Joins the engine of the main window, then shows the page.
class PageWindowGate extends StatefulWidget {
  final PageWindowLink link;
  const PageWindowGate({super.key, required this.link});

  @override
  State<PageWindowGate> createState() => _PageWindowGateState();
}

class _PageWindowGateState extends State<PageWindowGate> {
  final _boot = BootController();

  @override
  void initState() {
    super.initState();
    // Post-frame so the launch screen paints before the slow stages start.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) unawaited(_boot.start());
    });
  }

  @override
  void dispose() {
    _boot.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _boot,
    builder: (context, _) => switch (_boot.store) {
      final store? when _boot.done => PageWindowShell(
        store: store,
        link: widget.link,
      ),
      _ => LaunchScreen(controller: _boot, onRetry: _boot.start),
    },
  );
}

/// The mixer and its toolbar. Everything else opens in the main window.
class PageWindowShell extends StatefulWidget {
  final AppStore store;
  final PageWindowLink link;
  const PageWindowShell({super.key, required this.store, required this.link});

  @override
  State<PageWindowShell> createState() => _PageWindowShellState();
}

class _PageWindowShellState extends State<PageWindowShell>
    with WidgetsBindingObserver {
  late final ShellFxStore _fx;
  late final ShellScenesStore _scenes;
  late final MixerController _mixer;
  late final SharedSelection _sharedSelection;
  late final UndoKeys _undoKeys;
  final _pointers = HeldPointers();

  /// The page as it was, while the mixer is away.
  final _hold = PageHold();
  static const _place = 'mixer';
  Timer? _loop;
  String _title = '';

  /// Kept while the mixer is away, so no key moves.
  Set<BarItem> _closed = const {};

  @override
  void initState() {
    super.initState();
    final store = widget.store;
    _fx = ShellFxStore(store);
    _scenes = ShellScenesStore(store);
    _mixer = MixerController(
      store,
      buttonTargets: ShellButtonTargets(_fx, _scenes),
    )..addListener(_showTitle);
    _sharedSelection = SharedSelection(store, _mixer, away: () => false);
    store.fingersDown = () => _pointers.any;
    store.beforeLoss = _holdPage;
    store.letGo = _pointers.release;
    _undoKeys = UndoKeys(
      store,
      allowed: () =>
          mounted &&
          !_mixer.edit.active &&
          !_pointers.any &&
          ModalRoute.of(context)?.isCurrent != false,
    );
    WidgetsBinding.instance.addObserver(this);
    _foreground(WidgetsBinding.instance.lifecycleState);
    ScreenAwake.instance.use(this, !_resting);
    PrefsService.instance.addListener(_onPrefs);
    _tune();
    _showTitle();
  }

  @override
  void dispose() {
    ScreenAwake.instance.use(this, false);
    _loop?.cancel();
    PrefsService.instance.removeListener(_onPrefs);
    WidgetsBinding.instance.removeObserver(this);
    widget.store.fingersDown = null;
    widget.store.beforeLoss = null;
    widget.store.letGo = null;
    _hold.dispose();
    _undoKeys.dispose();
    _pointers.dispose();
    _sharedSelection.dispose();
    _mixer
      ..removeListener(_showTitle)
      ..dispose();
    _scenes.dispose();
    _fx.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) =>
      _foreground(state);

  void _foreground(AppLifecycleState? state) {
    final goesOn = AppWindow.goesOn(state);
    widget.store.monitorVisibilityChanged(goesOn);
    widget.store.gainVisibilityChanged(goesOn);
    if (!appInSight(state)) _scenes.closeReviews();
    // A window that is only not in front still shows its meters.
    _rest(
      state == AppLifecycleState.hidden || state == AppLifecycleState.paused,
    );
  }

  bool _resting = false, _toldQuiet = false;

  /// Nobody sees a minimised window. It gets no meters then, and the loop only
  /// keeps up with the mixer.
  void _rest(bool resting) {
    if (_resting == resting) return;
    _resting = resting;
    ScreenAwake.instance.use(this, !resting);
    unawaited(_tellQuiet());
    if (_loop == null) return;
    _tune();
    if (!resting) unawaited(_tick());
  }

  /// The loop asks again when it could not be sent.
  Future<void> _tellQuiet() async {
    final quiet = _resting;
    if (_toldQuiet == quiet) return;
    _toldQuiet = quiet;
    if (!await widget.store.setQuiet(quiet) && _toldQuiet == quiet) {
      _toldQuiet = !quiet;
    }
  }

  void _onPrefs() {
    if (!mounted) return;
    _tune();
    setState(() {});
  }

  int? _loopMs;

  void _tune() {
    final prefs = PrefsService.instance;
    MeterTuning.peakHoldMs = prefs.peakHold * 1000;
    MeterTuning.holdClips = prefs.holdClips;
    final ms = _resting
        ? 1000
        : (1000 / prefs.meterRate).round().clamp(16, 250);
    if (_loopMs == ms && _loop?.isActive == true) return;
    _loopMs = ms;
    _loop?.cancel();
    // The only poll loop of this window.
    _loop = Timer.periodic(Duration(milliseconds: ms), (_) => _tick());
  }

  Future<void> _tick() async {
    try {
      unawaited(_tellQuiet());
      await widget.store.pollMeters();
      if (!mounted) return;
      _fx.syncMeters();
      if (_hold.follow(
        widget.store.engine,
        live: (_) => !_away,
        gone: widget.store.engine.linkState == 'offline',
        hostLost: widget.store.hostLost,
        changed: () {
          if (mounted) setState(() {});
        },
      )) {
        setState(() {});
      }
    } catch (_) {
      // The next one tries again.
    }
  }

  /// There is no mixer, or it is back and its page would be half empty.
  bool get _away {
    final engine = widget.store.engine;
    return engine.strips.isEmpty ||
        widget.store.hostLost ||
        !engine.connected && engine.driver != 'sim' ||
        _hold.waits(engine, _place);
  }

  Future<void> _holdPage() async {
    await _hold.take(_away ? null : _place, widget.store.engine);
    if (!mounted) return;
    WidgetsBinding.instance.addPostFrameCallback((_) => _pointers.release());
  }

  void _showTitle() {
    final title = '${_mixer.activeLayer.name} - OpenFader';
    if (title == _title) return;
    _title = title;
    widget.link.showTitle(title);
  }

  void _ask(String? place) => widget.link.ask(PageWindowAsk(place: place));

  void _navigate(MixerDestination destination) {
    if (destination != MixerDestination.channel) return _ask(destination.name);
    final store = widget.store;
    final strip = store.engine.strips
        .where((strip) => strip.ch == store.channelIndex)
        .firstOrNull;
    widget.link.ask(
      PageWindowAsk(
        place: destination.name,
        strip: strip?.key,
        output: store.outputProcessingTarget,
        tab: store.tab.name,
      ),
    );
  }

  BarActions _actions(BuildContext context) {
    final engine = widget.store.engine;
    final known = engine.connected && engine.capsReady;
    return BarActions(
      onNavigate: _navigate,
      onSnapshotSteps: snapshotStepShortcut(
        context,
        _scenes,
        _mixer.midi.release,
      ),
      onRecorder: () => _ask('recorder'),
      onEditLayout: _mixer.edit.begin,
      onEditKey: _mixer.edit.beginAtKey,
      unavailable: {
        if (known && engine.fx.isEmpty && !engine.fxAsControls)
          BarItem.effects: 'The effects are not read yet.',
      },
      absent: {
        BarItem.talkback,
        BarItem.monitor,
        // As in the main window.
        ..._closed = closedKeys(_mixer, widget.store.blockedAccess) ?? _closed,
      },
      // The main window does not know which channels are chosen here.
      sharedSettings: false,
    );
  }

  Widget _toolbar({bool side = false}) => ConsoleBarCover(
    cover: _away
        ? LinkLostBar(
            stopped: const {
              'offline',
              'disconnected',
            }.contains(widget.store.engine.linkState),
            onConnections: () => _ask('connect'),
          )
        : SceneRecallBar(store: _scenes, showSuccess: false),
    child: ConsoleFocusArea(
      place: ConsoleAreaPlace.bar,
      child: ListenableBuilder(
        listenable: Listenable.merge([_mixer, _fx]),
        builder: (context, _) => MixerToolbar(
          controller: _mixer,
          side: side,
          compact:
              MediaQuery.sizeOf(context).width <
              AppDesign.compactToolbarBreakpoint,
          actions: _actions(context),
          onHome: () => _ask(null),
          homeLabel: 'Main window',
        ),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => ControlNotices(
    store: widget.store,
    mixerName: _mixer.connectionDisplayName,
    onReconnect: () => _ask('connect'),
    barTells: () {
      final store = widget.store;
      return store.engine.driver != 'sim' &&
          (store.losingHost || !store.engine.connected);
    },
    child: ListenableBuilder(
      listenable: widget.store,
      builder: (context, _) {
        final away = _away;
        if (away && !_hold.has(context, _place)) {
          return const U4Shell(
            header: SizedBox.shrink(),
            child: Center(
              child: ConsoleStatus(
                label: 'Waiting for the mixer',
                loading: true,
              ),
            ),
          );
        }
        final side = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
        return U4Shell(
          header: side ? const SizedBox.shrink() : _toolbar(),
          bottomSafeArea: false,
          child: _hold.over(
            context,
            _place,
            name: 'Mixer',
            waiting: away,
            child: () => MixerPage(
              controller: _mixer,
              embedded: true,
              sideToolbar: side ? _toolbar(side: true) : null,
              onHome: () => _ask(null),
              onNavigate: _navigate,
              bar: _actions(context),
            ),
          ),
        );
      },
    ),
  );
}
