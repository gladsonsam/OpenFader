// Shell navigation and composition. Responsibility-specific store adapters live
// beside this router and bind screens to AppStore through constructor injection.
// The shell owns the single shared 80 ms poll loop so every tab stays fresh.
// FX labels and engineering readouts come from provider caps.
// Stats frames are not yet parsed into EngineState.
library;

import '../core/plain_error.dart';
import '../core/recorder_error.dart';
import '../boot/host_transport.dart';
import '../core/app_window.dart';
import '../core/client_policy.dart';
import '../core/live_help.dart';
import '../core/held_pointers.dart';
import '../core/in_sight.dart';
import '../core/screen_awake.dart';
import '../core/plugin_access.dart';
import '../core/wifi_net.dart';
import '../core/join_link.dart';
import '../boot/browser_place.dart';
import '../boot/browser_session.dart';
import '../boot/desktop_host.dart';
import '../boot/remote_host.dart';
import '../desktop/app_updates.dart';
import '../desktop/desktop_integration.dart';
import '../desktop/page_windows.dart';
import '../ui/console.dart';
import '../widgets/remote_client_access.dart';

import 'dart:async';
import 'dart:ui' show ViewFocusEvent, ViewFocusState;

import 'package:flutter/services.dart' show KeyDownEvent, KeyEvent, LogicalKeyboardKey;
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:url_launcher/url_launcher.dart';

import '../mixer/geometry.dart';

import '../engine.dart';
import '../mixer/components/custom_button.dart'
    show buttonActionOn, runButtonAction;
import '../mixer/components/midi_sheet.dart';
import '../mixer/components/nameplate.dart' show OpenMixName;
import '../mixer/components/talkback_key.dart';
import '../mixer/components/meter.dart';
import '../mixer/components/bar_keys.dart';
import '../mixer/components/channel_choice.dart' show SharedSettingsBar;
import '../mixer/components/toolbar.dart';
import '../mixer/surface_layout.dart' show BarItem;
import '../widgets/feedback_eq.dart';
import '../widgets/live_help.dart';
import '../widgets/native_library.dart' show snapshotStepShortcut;
import '../core/selected_control_readout.dart';
import '../core/timings.dart';
import '../settings/prefs.dart';
import '../settings/settings_file.dart';
import '../settings/last_views.dart';
import '../settings/recents.dart';
import '../state/app_store.dart';
import '../u4law.dart' show fmtDb, panText;
import 'control_notices.dart';
import 'shell.dart';
import 'marketing_fixture.dart';
import '../screens/channel.dart';
import '../screens/channel_names.dart';
import '../screens/output_processing.dart';
import '../mixer/components/banks.dart';
import '../mixer/components/layout_panel.dart'
    show MonitorChannelsButton, cancelLayoutEdit;
import '../mixer/components/rail.dart';
import '../mixer/components/strip.dart';
import '../screens/channel_toolbar.dart';
import '../screens/connection.dart';
import '../screens/debug.dart';
import '../screens/console_controls.dart';
import '../screens/fx.dart';
import '../screens/join_dialog.dart';
import '../core/join_host.dart' show StripsAsked;
import '../screens/join_host.dart';
import '../screens/meters.dart';
import '../screens/monitor.dart';
import '../screens/start.dart';
import '../screens/personal_mix.dart';
import 'personal_mix_store.dart';
import '../mixer/controller.dart';
import '../mixer/shared_selection.dart';
import '../mixer/page.dart';
import '../mixer/start_layout.dart';
import '../screens/routing.dart';
import '../screens/recorder.dart';
import 'recorder_buttons.dart';
import 'recorder_store.dart';
import 'plugin_access.dart';
import 'remote_insert_stop.dart';
import '../screens/scenes.dart';
import '../core/prepared_transfer.dart';
import '../widgets/prepared_show.dart';
import '../widgets/scene_file_editor.dart';
import '../screens/settings.dart';

import 'connection_store.dart';
import 'held_page.dart';
import 'last_view.dart';
import 'last_view_screen.dart';
import '../mixer/components/bar_status.dart';
import 'routing_store.dart';
import 'scenes_store.dart';
import 'layout_file_store.dart';
import 'settings_store.dart';
import 'monitor_store.dart';
import 'live_help_store.dart';
import 'button_targets.dart';
import 'closed_keys.dart';
import 'fx_store.dart';
import 'join_host_store.dart';
import 'debug_store.dart';
import 'console_controls_store.dart';
import 'stop_over_dialogs.dart';
import 'undo_keys.dart';

/// Takes the place of a last view without a movement.
class _ServerRoute extends MaterialPageRoute<RemoteHost> {
  _ServerRoute({required this.still, required super.builder});
  final bool still;

  @override
  Duration get transitionDuration =>
      still ? Duration.zero : super.transitionDuration;
  @override
  Duration get reverseTransitionDuration => super.transitionDuration;
}

enum AppTab {
  mixer('Mixer'),
  recorder('Recorder'),
  meters('Meters'),
  monitor('Monitor'),
  channel('Channel'),
  scenes('Scenes'),
  fx('Effects'),
  routing('Routing'),
  names('Channel names'),
  /// A page of Settings.
  connect('Connections'),
  settings('Settings'),
  debug('Diagnostics'),
  consoleControls('Console controls');

  const AppTab(this.label);
  final String label;
}

class AppShell extends StatefulWidget {
  final DesktopIntegration? desktop;
  final EngineApi api;
  final AppStore store;
  final AppTab initialTab;

  // True when main won the real engine; false is the loud FAKE sim fallback.

  final bool isRealEngine;

  /// Already on its way to the last mixer. The shell disposes it.
  final ShellConnectionStore? connection;

  /// Has seen every frame since [connection] began. The shell disposes it.
  final LastViewRecorder? views;

  /// Shown until the last mixer is connected again. The shell disposes it.
  final LastView? lastView;

  /// Set when the page above the shell shows [lastView]. It takes the view
  /// away when this says nothing any more.
  final BarStatusSource? viewStatus;

  /// How far the page before this one was with the same view.
  final double progress;

  const AppShell({
    super.key,
    this.desktop,
    required this.api,
    required this.store,
    this.initialTab = AppTab.mixer,
    required this.isRealEngine,
    this.connection,
    this.views,
    this.lastView,
    this.viewStatus,
    this.progress = 0,
  });

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> with WidgetsBindingObserver {
  late AppTab _tab;

  // Soft-close resume: host stashed while backgrounded, verdict after return.
  final _pointers = HeldPointers();
  final _hold = PageHold();
  late final UndoKeys _undoKeys;

  /// The app is not on the screen.
  bool _away = false;

  /// Nor was it, until now.
  bool _wasAway = false;

  // Where Settings Close returns.
  AppTab _prevTab = AppTab.mixer;
  Timer? _shellLoop;
  final _channelFocus = ValueNotifier<ChannelFocus?>(null);
  final _fxReadout = ValueNotifier<SelectedControlReadoutData?>(null);
  Object? _fxReadoutSession;
  Object? _channelFocusTarget;

  String? _toldLibraryNotice;

  /// Says once what became of a damaged file with shows, to those who may
  /// change them.
  void _tellLibraryNotice() {
    final engine = widget.store.engine;
    final notice = engine.localLibrary?.notice;
    if (notice == null ||
        notice == _toldLibraryNotice ||
        engine.clientPolicy?.waiting == true ||
        engine.clientPolicy?.allowsSharedChanges == false) {
      return;
    }
    _toldLibraryNotice = notice;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      showConsoleNotice(
        context,
        ConsoleNotice(notice, icon: Icons.bookmarks_outlined, problem: true),
      );
    });
  }

  void _syncChannelFocus() {
    final store = widget.store;
    final target = (
      store.connectionEpoch,
      store.stripKey,
      store.bank,
      store.engine.driver,
      store.tab,
      store.outputProcessingTarget,
      store.outputEqSelector?.control.revision,
    );
    if (_channelFocusTarget == target &&
        _channelFocus.value?.matchesTarget?.call() != false) {
      return;
    }
    _channelFocusTarget = target;
    if (_tab == AppTab.channel) _rememberPage();
    _channelFocus.value = null;
  }

  // Start screen is the front door; the shell stays alive underneath so returning keeps state.

  late bool _showStart;

  late final MixerController _mixer;
  late final SharedSelection _sharedSelection;
  late final ShellPersonalMixStore _personalMix;
  int? _frontOfHouseRun;
  late final ShellConnectionStore _conn;
  late final ShellRoutingStore _routing;
  late final ShellScenesStore _scenes;
  late final PreparedTransfer _prepared;
  late final ShellSettingsStore _settings;
  late final ShellMonitorStore _monitor;
  late final ShellLiveHelpStore _liveHelp;

  /// One widget for all, so that only its store builds the page again.
  late final _monitorPage = MonitorPage(store: _monitor);
  late final ShellFxStore _fx;
  late final ShellDebugStore _debug;
  late final ShellConsoleControlsStore _consoleControls;
  late final ShellRecorderStore _recorder;
  late final _recorderButtons = RecorderButtons(
    _recorder,
    () => widget.api is HostTransport && !_recorderClosed,
  );
  late final _plugins = startPlugins(_host, _recorder);
  late final RemoteInsertStop? _remoteStop = switch (_host) {
    final host? when _plugins == null => RemoteInsertStop(host, _recorder),
    _ => null,
  };
  InsertStop? get _insertStop => _plugins ?? _remoteStop;
  HostTransport? get _host =>
      widget.api is HostTransport ? widget.api as HostTransport : null;

  /// The recorder track of the open channel, where it can have plugins.
  final _pluginTrack = ValueNotifier<int?>(null);
  ShellJoinHostStore? _joinHost;

  /// The windows that show one page each, next to this one.
  PageWindows? _pageWindows;
  bool _desktopQuitting = false;

  /// The mixer from memory: when the app starts, and where [_hold] has no
  /// picture of the mixer page.
  LastView? _lastView;
  late final LastViewRecorder _views;
  late final _ownStatus = BarStatusSource(
    widget.lastView == null || widget.viewStatus != null
        ? null
        : BarStatus(name: _viewName),
  )..advance(widget.progress);
  late BarStatusSource _viewStatus = widget.viewStatus ?? _ownStatus;

  /// What has been read of the page that waits under the view.
  ({bool read, double part}) _page = (read: false, part: 0);

  /// The mix and the page to go on with once a view from the last time is
  /// replaced by the mixer.
  late String? _mixBefore = widget.lastView?.personal.active != false
      ? null
      : widget.lastView!.store.selectedMixId;
  String? _pageAfter;

  /// How this device mixed on its host before. Null once the host has said
  /// what it may do now.
  String? _hostRole;
  ClientPolicy? _savedRights;

  @override
  void initState() {
    super.initState();
    _workGoesOn(AppWindow.goesOn(WidgetsBinding.instance.lifecycleState));
    final host = widget.api;
    _recorder = ShellRecorderStore(
      host: host is HostTransport ? host : null,
      controlAllowed: () =>
          host is! RemoteHost ||
          widget.store.engine.clientPolicy?.allowsSharedChanges != false,
      
      automaticContext: () {
        final app = widget.store;
        final engine = app.engine;
        // The host profile can patch several strips. Until it exposes the
        // complete write set, require unrestricted routing on this client.
        if (!engine.connected ||
            engine.clientPolicy?.allowsSharedChanges == false ||
            app.blockedAccess.isNotEmpty ||
            engine.locks.isNotEmpty) {
          return null;
        }
        return (
          engine.session,
          engine.syncEpoch,
          engine.driver,
          engine.clientId,
          app.controlAccessEpoch,
        );
      },
      names: () => {
        for (final family in widget.store.engine.topology)
          if (family['kind'] == 'in')
            for (var i = 0; i < EngineState.connectedCount(family); i++)
              (family['first'] as num).toInt() + i:
                  widget.store.assignmentStrips
                      .where(
                        (s) =>
                            s.ch == (family['first'] as num).toInt() + i &&
                            s.name.trim().isNotEmpty,
                      )
                      .firstOrNull
                      ?.name ??
                  '${family['name_prefix'] ?? family['label']} ${i + 1}',
      },
    );
    if (host is DesktopHost) {
      _joinHost = ShellJoinHostStore(
        host,
        hostComputerName,
        (key) => switch (widget.store.engine.strips
            .where((strip) => strip.key == key)
            .firstOrNull) {
          final strip? => widget.store.engine.stripName(strip),
          null => widget.store.mixName(key),
        },
        widget.store.isPersonalMix,
        widget.store.mixMembers,
      )..addListener(_deviceWaits);
    }
    openedJoinLink.addListener(_takeJoinLink);
    WidgetsBinding.instance.addPostFrameCallback((_) => _takeJoinLink());
    widget.desktop?.attach(
      this,
      _prepareDesktopQuit,
      hidden: () => _plugins?.closeWindows(),
    );
    widget.store.addListener(_updateDesktopStatus);
    _recorder.addListener(_updateDesktopStatus);
    _updateDesktopStatus();
    WidgetsBinding.instance.addObserver(this);
    // It can start in the tray, and is told nothing then.
    final started = WidgetsBinding.instance.lifecycleState;
    _away = _wasAway =
        started == AppLifecycleState.hidden ||
        started == AppLifecycleState.paused;
    widget.store.inSight = !_away;
    WifiNet.watch(_checkConnection);
    if (widget.api case final RemoteHost host) {
      host.removed.addListener(_onSignedOut);
    }
    _tab = widget.initialTab;
    _showStart =
        widget.api is! RemoteHost &&
        PrefsService.instance.startupDest != 'last';
    _personalMix = ShellPersonalMixStore(widget.store);
    _conn = widget.connection ?? ShellConnectionStore(widget.store);
    _views = widget.views ?? LastViewRecorder(widget.store);
    if (widget.api case final RemoteHost remote) {
      final role = PrefsService.instance.lastRole('${remote.endpoint}');
      if (role.isNotEmpty || widget.lastView != null) _hostRole = role;
    }
    _lastView = widget.lastView;
    _routing = ShellRoutingStore(widget.store);
    _scenes = ShellScenesStore(widget.store);
    _prepared = PreparedTransfer(
      widget.store,
      protectable: () => _scenes.protectable,
      mixerName: () => _mixer.connectionDisplayName,
      savedOn: () => switch (widget.api) {
        final RemoteHost host =>
          host.name.isEmpty ? host.endpoint.host : host.name,
        _ => null,
      },
    );
    _settings = ShellSettingsStore(
      widget.store,
      createAppUpdates(
        desktop: widget.desktop,
        automatic: () => PrefsService.instance.autoUpdate,
        busy: _updateBusy,
      )?..addListener(_onUpdates),
    );
    _monitor = ShellMonitorStore(widget.store, _settings);
    _liveHelp = ShellLiveHelpStore(
      widget.store,
      recorder: () => _recorder.state,
      onOpen: _openHint,
    );
    _fx = ShellFxStore(widget.store);
    _mixer = MixerController(
      widget.store,
      buttonTargets: ShellButtonTargets(_fx, _scenes, _recorderButtons),
    );
    _mixer.onShowMixer = () {
      if (mounted && _tab != AppTab.mixer) _go(AppTab.mixer);
    };
    _mixer.midi
      ..onlyLevels = (() => _personalMix.active)
      ..actionState = ((action) => buttonActionOn(_mixer, action))
      ..onAction = (action) {
        if (mounted && ModalRoute.of(context)?.isCurrent != false) {
          unawaited(runButtonAction(context, _mixer, action));
        }
      };
    if (host is DesktopHost && PageWindows.supported) {
      _pageWindows = PageWindows(onAsked: _showAsked);
      _mixer.onOpenWindow = _openPageWindow;
    }
    _sharedSelection = SharedSelection(
      widget.store,
      _mixer,
      away: () => _personalMix.active || _showStart,
    );
    _settings.layouts = ShellLayoutFileStore(_mixer);
    widget.store.fingersDown = () => _pointers.any;
    widget.store.beforeLoss = _holdPage;
    widget.store.letGo = _letGo;
    FocusManager.instance.addLateKeyEventHandler(_escape);
    _undoKeys = UndoKeys(
      widget.store,
      allowed: () =>
          mounted &&
          !_showStart &&
          (_personalMix.active ||
              const {
                AppTab.mixer,
                AppTab.channel,
              }.contains(_tab)) &&
          !_mixer.edit.active &&
          !_pointers.any &&
          ModalRoute.of(context)?.isCurrent != false,
    );
    _debug = ShellDebugStore(widget.store, recorder: () => _recorder.state);
    _consoleControls = ShellConsoleControlsStore(widget.store);
    _applyMeterTuning();
    PrefsService.instance.addListener(_onPrefs);
    // Single shared ticker: the only poll loop in the app because pages own no timer.

    _conn.page = _loadedPage;
    // Not before the mixer, which already speaks while it is made.
    _syncChannelFocus();
    widget.store.addListener(_syncChannelFocus);
    widget.store.addListener(_tellLibraryNotice);
    _tellLibraryNotice();
    _conn.addListener(_followView);
    _conn.loadProgress.addListener(_updateViewNote);
    _views.absentKeys = _absentKeys;
    BrowserPlace.instance?.onAsked = _addressTyped;
    _restartLoop();
    _tick();
    if (SettingsFile.takeNotice() case final notice?) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        showConsoleNotice(
          context,
          ConsoleNotice(notice, icon: Icons.settings, problem: true),
        );
      });
    }
    // Auto-reconnect stays off unless the preference enables it.

    final prefs = PrefsService.instance;
    if (widget.api is! RemoteHost &&
        prefs.reconnectLast &&
        prefs.reconnectArmed &&
        prefs.lastMixerAddr.isNotEmpty) {
      // A settled cold-start handshake skips the front door: the user asked
      // to keep mixing, not to tap Connect again after every relaunch.
      if (widget.connection?.arrived == true) {
        _coldReconnectEntered = true;
        _showStart = false;
        _resumeRole(prefs.lastMixerAddr);
        if (_lastView != null) _pageAfter = prefs.lastMixerAddr;
        scheduleMicrotask(_followView);
        return;
      }
      _coldReconnectAddr = prefs.lastMixerAddr;
      widget.store.addListener(_watchColdReconnect);
      _conn.addListener(_watchColdReconnect);
      if (widget.connection == null) {
        _conn.openWith(prefs.lastMixerAddr);
        unawaited(_reconnectLast(prefs.lastMixerAddr));
      }
    }
  }

  /// Why no new version can be downloaded or installed now.
  String? _updateBusy() => switch (_recorder.state) {
    {'transport': 'recording'} => 'Stop recording first.',
    {'transport': 'playing' || 'paused'} ||
    {'listening': true} => 'Close playback first.',
    _ => null,
  };

  bool _updateReady = false;

  void _onUpdates() {
    final ready = _settings.updates?.ready == true;
    if (mounted && ready != _updateReady) setState(() => _updateReady = ready);
  }

  void _updateDesktopStatus() {
    final engine = widget.store.engine;
    final recorder = _recorder.state['transport'];
    widget.desktop?.updateStatus(
      [
        !engine.connected
            ? 'Disconnected'
            : engine.noMixer
            ? 'Working offline'
            : 'Connected, ${engine.shownLinkName}',
        if (recorder == 'recording') 'Recording',
        if (recorder == 'playing') 'Playing',
      ].join(', '),
    );
  }

  Future<bool> _prepareDesktopQuit() async {
    const copying =
        'An import or export is running. Wait for it, or cancel it, then quit.';
    _mixer.midi.end();
    try {
      final api = widget.api;
      if (api is HostTransport && api.supportsAdministration) {
        // The part that this app copies itself is not known to the host.
        if (_recorder.copy.running) throw StateError(copying);
        if (_recorder.pending) {
          throw StateError(
            'The recorder is busy. Quit again in a moment.',
          );
        }
        // Read the host directly: the window may have been hidden for hours,
        // or a paired client may have started recording since the last frame.
        var state = await api.recorderRequest('state');
        if (state['error'] != null) throw StateError('${state['error']}');
        if (state['transfer'] != null) {
          throw StateError(copying);
        }
        if (state['soundcheck_pending'] == true ||
            (state['input_mode'] == 'recovery_required' &&
                state['manual_routing'] != true)) {
          throw StateError(
            'Bring back the live inputs in the Recorder before you quit.',
          );
        }
        if (state['manual_routing'] == true) {
          if (!mounted) return false;
          final stop = await showConsoleConfirmation(
            context,
            title: 'Stop playback?',
            message: 'You then switch the mixer back to its live inputs before OpenFader quits.',
            confirmLabel: 'Stop playback',
            danger: true,
          );
          if (!stop || !mounted) return false;
          await _recorder.command('stop_manual_output');
          if (_recorder.error != null) throw StateError(_recorder.error!);
          state = await api.recorderRequest('state');
          if (state['transport'] != 'stopped') {
            throw StateError('Playback did not stop. Try again.');
          }
          if (!mounted) return false;
          final restored = await showConsoleConfirmation(
            context,
            title: 'Restore live inputs',
            message: 'Playback has stopped. Switch the mixer back to its live inputs, then confirm.',
            confirmLabel: 'Live inputs restored',
          );
          if (!restored || !mounted) return false;
          await _recorder.command('return_manual_live', {
            'routing_restored': true,
          });
          if (_recorder.error != null) throw StateError(_recorder.error!);
          state = await api.recorderRequest('state');
          if (state['manual_routing'] == true) {
            throw StateError('The live inputs are not confirmed. Try again.');
          }
        }
        final transport = state['transport'];
        final needsStop =
            transport == 'recording' ||
            transport == 'playing' ||
            transport == 'paused';
        final soundcheck = state['input_mode'] == 'soundcheck';
        final inserts = state['inserts'];
        if (inserts is Map &&
            (inserts['running'] == true || inserts['pending'] == true)) {
          if (!mounted) return false;
          final sure = await showConsoleConfirmation(
            context,
            title: 'Turn off live inserts?',
            message: 'They go silent when OpenFader quits.',
            confirmLabel: 'Quit',
            danger: true,
          );
          if (!sure || !mounted) return false;
        }
        final devices = await _recorder.devicesHere();
        final lose = switch (devices) {
          0 => '',
          1 => 'One other device loses the mixer.',
          _ => '$devices other devices lose the mixer.',
        };
        if (!mounted) return false;
        if (!needsStop && !soundcheck && devices > 0) {
          final confirmed = await showConsoleConfirmation(
            context,
            title: 'Quit OpenFader?',
            message: lose,
            confirmLabel: 'Quit',
            danger: true,
          );
          if (!confirmed || !mounted) return false;
        }
        if (needsStop || soundcheck) {
          final confirmed = await showConsoleConfirmation(
            context,
            title: transport == 'recording'
                ? 'Stop recording and quit?'
                : 'Stop playback and quit?',
            message: [
              if (transport == 'recording')
                'The recording ends and the take is saved.'
              else if (state['listening'] == true)
                'The take stops playing.'
              else
                'The take stops playing and the mixer returns to its live inputs.',
              if (devices > 0) lose,
            ].join(' '),
            confirmLabel: 'Stop and quit',
            danger: true,
          );
          if (!confirmed || !mounted) return false;
          await _recorder.command('stop');
          if (_recorder.error != null) throw StateError(_recorder.error!);
          state = await api.recorderRequest('state');
          if (state['input_mode'] == 'soundcheck') {
            await _recorder.command('return_live');
            if (_recorder.error != null) throw StateError(_recorder.error!);
          }
        }
        // Stop UI polling before requesting shutdown: the desktop transport
        // otherwise reconnects automatically when its WebSocket closes.
        _desktopQuitting = true;
        _workGoesOn(false);
        _shellLoop?.cancel();
        _pageWindows?.closeAll();
        if (!await _recorder.quitHost()) {
          throw StateError(
            _recorder.error ?? 'The recorder could not confirm that it stopped.',
          );
        }
      } else {
        _desktopQuitting = true;
        _workGoesOn(false);
        _shellLoop?.cancel();
        // A remote host belongs to another computer and must remain running.
        if (api is RemoteHost) {
          await api.disconnect();
        } else {
          await _saveView();
          await widget.store.sendCommand(Cmds.disconnect());
        }
      }
      return true;
    } catch (error) {
      _desktopQuitting = false;
      _workGoesOn(true);
      _restartLoop();
      if (mounted) {
        await showConsoleDialog<void>(
          context,
          builder: (context) => ConsoleDialog(
            title: 'OpenFader is still running',
            message: plainError(error),
            actions: [
              ConsoleButton(
                label: 'OK',
                variant: ConsoleButtonVariant.primary,
                size: ConsoleButtonSize.regular,
                onPressed: () => Navigator.pop(context),
              ),
            ],
          ),
        );
      }
      return false;
    }
  }

  String? _coldReconnectAddr;
  bool _coldReconnectEntered = false;
  ({int run, MixerType type})? _pendingColdProbe;

  void _watchColdReconnect() {
    final addr = _coldReconnectAddr;
    if (addr == null || _coldReconnectEntered || !mounted) return;
    final engine = widget.store.engine;
    if (engine.clientPolicy?.waiting == true) return;
    final probe = _pendingColdProbe;
    if (probe != null) {
      _pendingColdProbe = null;
      // Finish the current metadata drain before starting the saved probe.
      // A manual connection or a settings change supersedes startup.
      scheduleMicrotask(() {
        final prefs = PrefsService.instance;
        if (mounted &&
            _coldReconnectAddr == addr &&
            probe.run == _conn.connectionRun &&
            prefs.reconnectLast &&
            prefs.reconnectArmed &&
            prefs.lastMixerAddr == addr &&
            engine.clientPolicy?.waiting != true) {
          _conn.probe(addr, mixerType: probe.type);
        } else {
          _conn.openWithout();
        }
      });
    }
    if (!engine.connected || engine.noMixer || engine.linkIp.isEmpty) {
      return;
    }
    // The row of the mixer shows the progress until its page is complete.
    if (_conn.probing) return;
    if (_conn.canonicalHost(engine.linkIp) == _conn.canonicalHost(addr)) {
      _coldReconnectEntered = true;
      _coldReconnectAddr = null;
      widget.store.removeListener(_watchColdReconnect);
      _conn.removeListener(_watchColdReconnect);
      setState(() {
        _showStart = false;
        _resumeRole(addr);
      });
      // Where the page from memory is on screen, nothing moves.
      _lastView == null ? _resumePage(addr) : _pageAfter = addr;
    }
  }

  /// The list of mixers still says that the last one did not answer, and
  /// nothing else was chosen, opened or touched. Cancel and every other choice
  /// take that message away or aim at something else.
  bool get _startWaits {
    final addr = _coldReconnectAddr, prefs = PrefsService.instance;
    return addr != null &&
        mounted &&
        _showStart &&
        _lastView == null &&
        _tab != AppTab.settings &&
        _conn.connectError != null &&
        _conn.lastProbe == addr &&
        prefs.lastMixerAddr == addr &&
        prefs.reconnectLast &&
        prefs.reconnectArmed &&
        !_serverConnecting &&
        !_pointers.any &&
        ModalRoute.of(context)?.isCurrent != false;
  }

  /// The connection that was left for the list of mixers. Opening it again
  /// asks for the role.
  int? _leftRun;

  /// Runs from Work offline until its mixer is there, so that nothing of an
  /// empty one is seen.
  final _offlineWait = Stopwatch();

  /// The model that was asked for with [_prepareShow].
  ({String driver, String model, String label})? _offlineShow;

  void _openOffline() {
    if (!_offlineWait.isRunning) return;
    final engine = widget.store.engine;
    final show = _offlineShow;
    final ready =
        _conn.isOffline &&
        engine.prepared == (show != null) &&
        (show == null ||
            engine.driver == show.driver && engine.model == show.model) &&
        engine.capsReady &&
        engine.strips.isNotEmpty &&
        widget.store.mixerIdentified;
    final limit = Duration(seconds: show == null ? 2 : 10);
    if (!ready && _offlineWait.elapsed < limit) return;
    _offlineWait.stop();
    // The page of another mixer is not the one that was asked for.
    if (!ready && show != null) {
      if (_showStart && !_conn.probing) {
        showConsoleNotice(
          context,
          ConsoleNotice(
            'The prepared show for the ${show.label} did not open. Try again.',
            icon: Icons.block,
            problem: true,
          ),
        );
      }
      return;
    }
    if (_showStart && !_conn.probing) _enterMixer();
  }

  Future<void> _prepareShow(BuildContext anchor) async {
    final picked = await choosePreparedShow(anchor, widget.store);
    if (picked == null || !mounted || !_showStart || _conn.probing) return;
    final (:show, :fresh) = picked;
    if (show.open && _conn.showOpen && !fresh) return _enterMixer();
    if (_conn.isConnected && !_mixer.noMixer) {
      final leave = await showConsoleConfirmation(
        context,
        title: 'Disconnect from ${_mixer.connectionDisplayName}?',
        message: 'A show is prepared without a mixer.',
        confirmLabel: 'Disconnect',
      );
      if (!leave || !mounted || !_showStart || _conn.probing) return;
    }
    _offlineShow = (
      driver: show.driver,
      model: show.model,
      label: show.label,
    );
    _conn.openShow(show.driver, show.model, fresh: fresh);
    _offlineWait
      ..reset()
      ..start();
  }

  void _openPrepared({bool undo = false}) =>
      unawaited(showPreparedTransfer(context, _prepared, undo: undo));

  /// Null where this mixer cannot be prepared.
  PreparedAccess? _preparedAccess(AppStore store) =>
      store.engine.prepared
      ? (onOpen: null, onUndo: null)
      : !store.canPrepareMixer
      ? null
      : (
          onOpen: _openPrepared,
          onUndo: store.preparedUndo == null
              ? null
              : () => _openPrepared(undo: true),
        );

  void _enterMixer() {
    setState(() {
      _showStart = false;
      _resumeKnown();
    });
    if (_mixerAddr case final addr?) _resumePage(addr);
  }

  void _resumeKnown() {
    if (_mixerAddr case final addr?
        when _choosingRole && _leftRun != _conn.connectionRun) {
      _resumeRole(addr);
    }
  }

  static const _keptPages = {
    AppTab.mixer,
    AppTab.recorder,
    AppTab.meters,
    AppTab.monitor,
    AppTab.channel,
    AppTab.scenes,
    AppTab.fx,
    AppTab.routing,
    AppTab.names,
    AppTab.consoleControls,
  };

  void _rememberPage() {
    final addr = _mixerAddr;
    if (addr == null ||
        _showStart ||
        _personalMix.active ||
        !widget.store.engine.connected ||
        _frontOfHouseRun != _conn.connectionRun ||
        !_keptPages.contains(_tab)) {
      return;
    }
    final page = _tab != AppTab.channel
        ? _tab.name
        : widget.store.outputProcessingTarget == null
        ? '${_tab.name}:${widget.store.stripKey}'
        : AppTab.mixer.name;
    final prefs = PrefsService.instance;
    if (prefs.lastPage(addr) != page) unawaited(prefs.setLastPage(addr, page));
  }

  /// The open page as an address, for a browser.
  String get _place {
    if (_showStart || _choosingRole || _personalMix.active) return '/';
    final store = widget.store;
    return '/${[
      ...switch (_tab) {
        AppTab.channel => switch (store.outputProcessingTarget) {
          final output? => ['output', output, store.tab.name],
          null => [_tab.name, store.stripKey, store.tab.name],
        },
        AppTab.settings => [_tab.name, _settingsPlace.section.name],
        AppTab.recorder => [
          _tab.name,
          if (_recorderPlace.playback) 'playback',
          if (_recorderPlace.pluginsShown) 'plugins',
        ],
        AppTab.fx => [_tab.name, if (_fx.slot case final slot?) '$slot'],
        _ => [_tab.name],
      }.map(Uri.encodeComponent),
    ].join('/')}';
  }

  /// Counts the addresses of an output, so one that is typed again opens too.
  int _outputsAsked = 0;

  /// False where there is no such page here.
  bool _openPlace(String place) {
    final List<String> parts;
    try {
      parts = Uri.parse(place).pathSegments;
    } on FormatException {
      return false;
    }
    final store = widget.store;
    final part = parts.length > 1 ? parts[1] : '';
    void openTab() {
      final tab = ChannelTab.values
          .where((tab) => parts.length > 2 && tab.name == parts[2])
          .firstOrNull;
      if (tab != null) store.setTab(tab);
    }

    if (parts.firstOrNull == 'output') {
      store.openOutputProcessing(part);
      if (store.outputProcessingTarget != part) return false;
      _channelFocus.value = null;
      _outputsAsked++;
      openTab();
      _go(AppTab.channel);
      return true;
    }
    final tab = AppTab.values
        .where((tab) => tab.name == parts.firstOrNull)
        .firstOrNull;
    if (tab == null || _closed(tab)) return false;
    switch (tab) {
      case AppTab.channel:
        if (!_goToStrip(part)) return false;
        openTab();
      case AppTab.settings:
        final section = SettingsSection.values
            .where((section) => section.name == part)
            .firstOrNull;
        if (section != null) _settingsPlace.open(section);
      case AppTab.recorder:
        _recorderPlace.playback = part == 'playback';
        _recorderPlace.plugins =
            _plugins != null && parts.skip(1).contains('plugins');
      case AppTab.fx:
        final slot = int.tryParse(part);
        if (slot != null) _fx.selectSlot(slot);
      default:
    }
    _go(tab);
    return true;
  }

  /// Opens the address that was typed. What lies over the open page belongs to
  /// that page and goes first, unless it must be answered.
  void _openTyped(String place) {
    final own = ModalRoute.of(context);
    Navigator.of(context).popUntil(
      (route) =>
          route == own || route.popDisposition == RoutePopDisposition.doNotPop,
    );
    if (own?.isCurrent != false) _openPlace(place);
  }

  bool _goToStrip(String key) {
    final strip = widget.store.engine.strips
        .where((strip) => strip.key == key)
        .firstOrNull;
    if (strip == null) return false;
    _mixer.goTo(strip.ch);
    return widget.store.stripKey == key;
  }

  /// The page in the address the app was opened with.
  bool _openAsked() => switch (BrowserPlace.instance?.take()) {
    final place? => _openPlace(place),
    null => false,
  };

  /// The page that was open on this mixer. The mixer itself knows its layer.
  void _resumePage(String addr) {
    if (_frontOfHouseRun != _conn.connectionRun) return;
    if (_openAsked()) return;
    final saved = PrefsService.instance.lastPage(addr);
    final name = saved.split(':').first;
    final tab = _keptPages.where((tab) => tab.name == name).firstOrNull;
    if (tab == null || _closed(tab)) return;
    if (tab == AppTab.channel) {
      final key = saved.substring(name.length).replaceFirst(':', '');
      if (!_goToStrip(key)) return;
    }
    _go(tab);
  }

  /// Whether [tab] is a page without a key here.
  bool _closed(AppTab tab) => switch (tab) {
    AppTab.recorder => _recorderClosed,
    AppTab.consoleControls =>
      widget.store.engine.clientPolicy?.allowsSharedChanges == false,
    _ =>
      closedKeys(_mixer, widget.store.blockedAccess)?.contains(switch (tab) {
            AppTab.fx => BarItem.effects,
            AppTab.routing => BarItem.routing,
            AppTab.scenes => BarItem.scenes,
            AppTab.names => BarItem.names,
            _ => null,
          }) ??
          false,
  };

  /// This mixer was in use here before. Opening it again goes on the same way,
  /// under this device's access limits as they are now.
  void _resumeRole(String addr) {
    final role = PrefsService.instance.lastRole(addr);
    if (role == 'front') {
      _frontOfHouseRun = _conn.connectionRun;
    } else if (role.isNotEmpty) {
      for (final choice in _personalMix.choices) {
        if (choice.id == role) {
          _personalMix.enter(choice);
          break;
        }
      }
    }
  }

  void _dropView() {
    final view = _lastView;
    if (view == null) return;
    _lastView = null;
    _mixBefore = null;
    _setViewStatus(null);
    if (mounted) setState(() {});
    unawaited(view.disposeLater());
  }

  bool _allRead = false;
  final _roleWait = Stopwatch();

  /// A joined device goes on as before if the host still allows it. What it
  /// may do now comes from the host, never from memory.
  void _resumeHostRole() {
    final role = _hostRole;
    if (role == null ||
        _personalMix.rightsUnknown ||
        !widget.store.engine.connected) {
      return;
    }
    final asked = role.isEmpty || _personalMix.active || !_roleOpen;
    if (!asked && role != 'front') {
      final choice = _personalMix.choices
          .where((choice) => choice.id == role)
          .firstOrNull;
      if (choice != null) {
        _personalMix.enter(choice);
      } else if (!_personalMix.allRead &&
          widget.store.engine.loadProgress?.finished != true &&
          _roleWait.elapsed < ShellConnectionStore.levelsLimit) {
        _roleWait.start();
        return; // The mixes are not in yet.
      }
    } else if (!asked && !_personalMix.assigned) {
      _frontOfHouseRun = _conn.connectionRun;
      if (_mixerAddr case final addr? when _lastView == null) _resumePage(addr);
    }
    _hostRole = null;
    // Another choice than before starts from the page that asks for it.
    if (_choosingRole) _dropView();
    if (mounted) setState(() {});
  }

  /// The connection is lost. The open page stays as it is until the mixer has
  /// been read again, and what a finger holds on it is let go.
  Future<void> _holdPage() async {
    final open =
        !_showStart &&
        (_personalMix.active ? _personalMix.valid : !_choosingRole) &&
        _mixerPages.contains(_tab) &&
        !_needsMixer(_tab);
    await _hold.take(open ? _placeOf(_tab) : null, widget.store.engine);
    // Whatever was touched meanwhile. Its faders are gone by then, so nothing
    // is sent.
    WidgetsBinding.instance.addPostFrameCallback((_) => _letGo());
  }

  /// Ends the drags on a page of the mixer.
  void _letGo() {
    if (!mounted || !_personalMix.active && !_mixerPages.contains(_tab)) {
      return;
    }
    _pointers.release();
  }

  static const _ownMix = 'own mix';

  /// What a page is held as. A mix of one's own is no page of the engineer.
  Object _placeOf(AppTab tab) =>
      tab == AppTab.mixer && _personalMix.active ? _ownMix : tab;

  void _followHeld() {
    final engine = widget.store.engine;
    if (_hold.follow(
          engine,
          live: (place) =>
              !_needsMixer(place is AppTab ? place : AppTab.mixer),
          hostLost: widget.store.hostLost,
          gone:
              _showStart ||
              (_hold.place == _ownMix) != _personalMix.active ||
              engine.driver == 'sim' ||
              engine.linkState == 'offline' ||
              engine.connected &&
                  _conn.viewUnavailable &&
                  !_personalMix.active,
          changed: () {
            if (mounted) setState(() {});
          },
        ) &&
        mounted) {
      setState(() {});
    }
  }

  /// In the bar over a page that stays while the mixer is away. A page with
  /// nothing to show says it itself.
  LinkLostBar? _linkLost() {
    final engine = widget.store.engine;
    if (_signedOut) {
      return _atConnections ||
              _needsMixer(_tab) && !_hold.has(context, _placeOf(_tab))
          ? null
          : const LinkLostBar(stopped: true, onSignIn: reloadBrowserSession);
    }
    if (_atConnections ||
        engine.driver == 'sim' ||
        engine.linkState == 'offline') {
      return null;
    }
    final waiting = _needsMixer(_tab);
    if (waiting
        ? !_hold.has(context, _placeOf(_tab))
        : engine.connected && !widget.store.hostLost) {
      return !waiting &&
              _tellsOld &&
              _mixerPages.contains(_tab) &&
              // These have the same place, and a Stop.
              _scenes.recallNotice?.pending != true &&
              !_prepared.writing
          ? const LinkLostBar.reading()
          : null;
    }
    final stopped = _linkStopped;
    // Nothing was connected yet.
    if (stopped && !waiting && engine.linkState.isEmpty) return null;
    if (_personalMix.active) {
      return LinkLostBar(stopped: stopped, onTryAgain: _tryAgain);
    }
    return LinkLostBar(
      stopped: stopped,
      // The host connects the mixer for a joined device.
      onReconnect: widget.api is RemoteHost ? null : _retryView,
      onConnections: () => _go(AppTab.connect),
    );
  }

  /// The same in a few words, for a page whose bar has no place for it. Null
  /// while the mixer answers.
  String? get _linkTrouble {
    final engine = widget.store.engine;
    return _linkLost()?.text ??
        (engine.connected && engine.mixerSilent ? MixerSilentLane.text : null);
  }

  /// The computer has ended the sign-in of this browser, so the page cannot
  /// connect again without a new one.
  bool get _signedOut => switch (widget.api) {
    final RemoteHost host => kIsWeb && host.removed.value,
    _ => false,
  };

  void _onSignedOut() {
    if (mounted) setState(() {});
  }

  Widget _signedOutStatus() => const ConsoleStatus(
    label: 'Signed out',
    icon: Icons.login,
    action: ConsoleButton(label: 'Sign in', onPressed: reloadBrowserSession),
  );

  /// Nobody looks for the mixer any more.
  bool get _linkStopped {
    final engine = widget.store.engine;
    // A host that is back tells about its mixer in a moment.
    final asking =
        widget.store.hostLost ||
        _personalMix.rightsUnknown ||
        widget.api is RemoteHost && engine.linkState.isEmpty;
    return !engine.connected &&
        !asking &&
        !_conn.recovering &&
        !_conn.probing;
  }

  /// What a musician can do about a mixer that is away. A joined device looks
  /// for its host all the time, and the host for the mixer.
  VoidCallback? get _tryAgain => widget.api is RemoteHost
      ? null
      : _linkStopped
      ? _retryView
      : _conn.checkConnection;

  /// Keep the view of a mixer that was read, show it when the connection is
  /// lost, and drop it when another mixer answers.
  void _followView() {
    _resumeMix();
    _readPage();
    _resumeHostRole();
    _personalMix.follow();
    if (_personalMix.active) _conn.acceptCurrentView();
    final engine = widget.store.engine;
    final read = engine.connected && engine.loadProgress?.finished == true;
    final remote = widget.api is RemoteHost;
    final rights = engine.clientPolicy;
    if (read != _allRead ||
        remote && read && rights?.waiting != true &&
            !identical(rights, _savedRights)) {
      _allRead = read;
      _savedRights = rights;
      if (read) unawaited(_saveView());
    }
    if (_joining) return _updateViewNote();
    final view = _lastView;
    if (view == null ||
        !engine.connected ||
        engine.mixerSilent ||
        _personalMix.waiting) {
      _viewWait
        ..stop()
        ..reset();
    } else {
      _viewWait.start();
      _keepPace();
    }
    if (view != null) {
      final live = !_showStart && !_needsMixer(AppTab.mixer);
      final left = _showStart
          ? _coldReconnectAddr == null
          : _personalMix.rightsUnknown
          ? false
          : engine.noMixer ||
                const {'offline', 'disconnected'}.contains(engine.linkState);
      if (live || left || _conn.viewUnavailable || view.contradicts(engine)) {
        _dropView();
        final page = _pageAfter;
        _pageAfter = null;
        // In the same frame, so that nothing is seen of the mixer page.
        if (live && page != null) _resumePage(page);
      } else {
        _updateViewNote();
      }
      return;
    }
    final lost = _views.lost;
    if (remote) return;
    if (lost == null || _showStart || !_needsMixer(AppTab.mixer)) {
      if (engine.connected) _views.lost = null;
      return;
    }
    _views.lost = null;
    if (lost.complete) unawaited(_saveView(lost.view));
    unawaited(_showLost(lost.view));
  }

  /// The strips whose previews are in sight on the mixer page.
  Iterable<int> get _inSight {
    if (_lastView?.store.stripsOnScreen case final seen?
        when seen.isNotEmpty) {
      return seen;
    }
    final window = WidgetsBinding.instance.platformDispatcher.views.first;
    final width = window.physicalSize.width / window.devicePixelRatio;
    return widget.store.engine.strips
        .take((width / MixerGeometry.maxStripWidth).ceil() * 2)
        .map((strip) => strip.ch);
  }

  ({bool read, double part}) _loadedPage() {
    final strips = [..._inSight];
    widget.store.showStrips(strips);
    if (_mixBefore != null) return (read: false, part: 0);
    return _mixer.pageLoad(
      personalMix: _personalMix.active,
      onScreen: strips,
    );
  }

  void _readPage() {
    if (_lastView == null || !_conn.reached) return;
    _page = _loadedPage();
  }

  /// The faders go on with the mix that they had.
  void _resumeMix() {
    final mix = _mixBefore, store = widget.store;
    if (mix == null ||
        !_conn.reached ||
        !store.engine.capsReady ||
        _lastView?.contradicts(store.engine) != false) {
      return;
    }
    if (_personalMix.active || mix == store.selectedMixId) {
      _mixBefore = null;
    } else if (store.busRows.any((row) => row.id == mix)) {
      _mixBefore = null;
      store.selectBus(mix);
    } else if (store.engine.loadProgress?.levelsReady == true) {
      // The mixer has no such mix any more.
      _mixBefore = null;
    }
  }

  /// Only where the open page could not be kept: it was not on the screen, or
  /// the window has another size now. Otherwise this view waits unseen.
  Future<void> _showLost(String text) async {
    final view = await LastView.open(
      text,
      role: _personalMix.active ? _personalMix.id : 'front',
      keepSelection: true,
    );
    if (view == null) return;
    if (!mounted || _lastView != null || !_needsMixer(AppTab.mixer) ||
        !_personalMix.active && _choosingRole) {
      return view.dispose();
    }
    view.mixer.selectLike(_mixer);
    _page = (read: false, part: 0);
    _viewStatus = _ownStatus
      ..again(fromStart: true)
      ..at.value = BarStatus(name: _viewName);
    setState(() => _lastView = view);
    _updateViewNote();
  }

  Future<void> _saveView([String? lost]) async {
    final api = widget.api;
    final addr = api is RemoteHost
        ? '${api.endpoint}'
        : PrefsService.instance.lastMixerAddr;
    // Signing in again could give other rights, so only a joined device has
    // a view.
    if (api is RemoteHost && (api.deviceToken == null || api.removed.value)) {
      return;
    }
    // A mixer that was forgotten leaves nothing behind.
    if (api is! RemoteHost &&
            _conn.canonicalHost(addr) !=
                _conn.canonicalHost(widget.store.engine.linkIp) ||
        !RecentMixers.instance.items.any((row) => row.addr == addr)) {
      return;
    }
    final view = lost ?? _views.capture();
    if (view != null) await LastViews.save(addr, view);
  }

  final _hostLooked = Stopwatch();
  bool _hostAsked = false;
  int _hostMissed = 0;

  /// Asks now and then whether the host is back, while its last view is shown.
  void _lookForHost() {
    final lifecycle = WidgetsBinding.instance.lifecycleState;
    if (!_joining ||
        _serverConnecting ||
        !_viewFailed ||
        lifecycle == AppLifecycleState.paused ||
        lifecycle == AppLifecycleState.hidden) {
      _hostLooked
        ..stop()
        ..reset();
      return;
    }
    _hostLooked.start();
    if (_hostAsked || _hostLooked.elapsed < const Duration(seconds: 5)) return;
    _hostAsked = true;
    final addr = PrefsService.instance.lastMixerAddr;
    unawaited(() async {
      try {
        final endpoint = RemoteHost.parseAddress(addr);
        final prefs = await SharedPreferences.getInstance();
        final known = prefs.getString(RemoteHost.pinKey(endpoint));
        var here = false;
        try {
          final server = await RemoteHost.inspect(
            addr,
            trustedFingerprint: known,
          );
          here = !server.identityChanged;
        } catch (_) {
          // It can be somewhere else.
        }
        if (here) {
          _hostMissed = 0;
        } else if (++_hostMissed % 6 != 0 ||
            await _movedTo(endpoint, known) == null) {
          return;
        }
        if (mounted && _joining && !_serverConnecting) _retryView();
      } catch (_) {
        // Still away.
      } finally {
        _hostAsked = false;
        _hostLooked.reset();
      }
    }());
  }

  /// Leave the mixer from memory for the list of mixers.
  void _leaveView() {
    if (widget.api is RemoteHost) {
      unawaited(_leaveServer());
      return;
    }
    if (_joining) {
      // The host may still answer.
      _serverRun++;
      _serverConnecting = false;
      _serverConnectionError = null;
      return _endJoining();
    }
    _coldReconnectAddr = null;
    widget.store.removeListener(_watchColdReconnect);
    _conn.removeListener(_watchColdReconnect);
    if (_conn.probing) {
      _conn.cancelProbe();
    } else {
      _conn.dismissConnectError();
    }
    _dropView();
    if (!_showStart) _openConnectionsHome();
  }

  void _retryView() {
    _viewStatus.again(fromStart: true);
    if (_joining) {
      // The attempt that takes long opens nothing any more.
      _serverRun++;
      _serverConnecting = false;
      unawaited(_connectServer(PrefsService.instance.lastMixerAddr));
      return;
    }
    _conn.leaveAttempt();
    final addr = _conn.lastProbe;
    final host = addr == null || addr.isEmpty
        ? PrefsService.instance.lastMixerAddr
        : addr;
    _conn.dismissConnectError();
    if (_showStart) {
      unawaited(_reconnectLast(host));
    } else {
      _conn.probe(
        host,
        mixerType: MixerType.fromDriver(widget.store.engine.driver),
        keepMix: _lastView?.store,
      );
      // The same mix goes on. The role was chosen already.
      if (!_personalMix.active) _frontOfHouseRun = _conn.connectionRun;
    }
  }

  String get _viewName => switch (widget.api) {
    RemoteHost(:final endpoint) => RecentMixers.nameOf('$endpoint'),
    _ => RecentMixers.nameOf(PrefsService.instance.lastMixerAddr),
  };

  /// The page over the shell that shows the view has its status too.
  Widget _lastViewScreen(LastView view) => _viewStatus == widget.viewStatus
      ? const SizedBox.expand()
      : LastViewScreen(view: view, status: _viewStatus);

  /// Nothing goes on by itself under the view.
  bool _viewFailed = false;
  bool _viewReached = false;

  void _updateViewNote() {
    final view = _lastView;
    if (view == null) return;
    final engine = widget.store.engine;
    final joined = widget.api is RemoteHost;
    final error = _joining ? _serverConnectionError : _conn.connectError;
    final waiting = _joining
        ? error == null
        : joined || _showStart ||
        _conn.probing ||
        _conn.recovering ||
        engine.connected && _viewWaits;
    _viewFailed = error != null || !waiting;
    final reached = _conn.reached && !engine.mixerSilent && !_joining;
    if (reached && !_viewReached) _viewStatus.again();
    _viewReached = reached;
    _viewStatus.advance(_conn.partOf(_page));
    final trouble = _viewFailed
        ? 'Not connected'
        : !_viewStatus.slow
        ? ''
        : reached
        ? 'Connecting takes long'
        : _joining || widget.store.transportError.isNotEmpty
        ? 'Computer not answering'
        : 'Mixer not answering';
    _setViewStatus(
      BarStatus(
        name: _viewName,
        trouble: trouble,
        detail: trouble.isEmpty
            ? ''
            : error ?? (joined || _joining ? '' : _conn.progressHint),
        // Someone who joined for one mix has no other mixer to go to.
        onLeave: _viewFailed || !view.personal.assigned ? _leaveView : null,
        // A joined device has no say in what its host is doing.
        onRetry: joined && !_viewFailed ? null : _retryView,
      ),
    );
  }

  /// The page that shows the status may be above this one.
  void _setViewStatus(BarStatus? status) {
    final shown = _viewStatus.at;
    if (SchedulerBinding.instance.schedulerPhase !=
        SchedulerPhase.persistentCallbacks) {
      shown.value = status;
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) shown.value = status;
    });
  }

  void _startMixing(StartLayout start) {
    _rememberRole('front');
    _mixer.focusSelected();
    final run = _conn.connectionRun;
    setState(() => _frontOfHouseRun = run);
    _openAsked();
    _rememberPage();
    // Layouts belong to a mixer, so wait until it has said which one it is.
    void apply() {
      final current = mounted && run == _conn.connectionRun;
      if (current && !widget.store.mixerIdentified) return;
      _conn.removeListener(apply);
      if (current && !_mixer.edit.active) {
        unawaited(PrefsService.instance.startWith(start, _mixer.mixerScope));
      }
    }

    _conn.addListener(apply);
    apply();
  }

  /// What the mixer in use is remembered by.
  String? get _mixerAddr => _conn.isOffline
      ? null
      : switch (widget.api) {
          RemoteHost(:final endpoint) => '$endpoint',
          _ => _conn.lastProbe,
        };

  void _rememberRole(String role) {
    final addr = _mixerAddr;
    if (addr == null) return;
    unawaited(PrefsService.instance.setLastRole(addr, role));
  }

  Future<void> _reconnectLast(String addr) async {
    final run = _conn.connectionRun;
    final driver = await RecentMixers.savedDriverFor(addr);
    if (mounted && run == _conn.connectionRun && _coldReconnectAddr == addr) {
      if (driver == MixerType.server.driver) {
        _coldReconnectAddr = null;
        widget.store.removeListener(_watchColdReconnect);
        _conn.removeListener(_watchColdReconnect);
        _joining = _lastView != null;
        _conn.openWithout();
        await _connectServer(addr);
      } else if (widget.api is SessionEngineApi &&
          widget.store.engine.clientPolicy?.waiting == true) {
        _pendingColdProbe = (run: run, type: MixerType.fromDriver(driver));
      } else {
        _conn.probe(addr, mixerType: MixerType.fromDriver(driver));
      }
    }
  }

  @override
  void didChangeViewFocus(ViewFocusEvent event) {
    if (event.state == ViewFocusState.unfocused) _settings.cancelTalkback();
  }

  /// Otherwise a running mix copy, mix draft or gain change stops.
  void _workGoesOn(bool on) {
    widget.store.monitorVisibilityChanged(on);
    widget.store.gainVisibilityChanged(on);
  }

  // A phone in a pocket sleeps, and the system may close the sockets. Coming
  // back means to go on mixing, so the mixer is asked at once whether it is
  // still there. A connection that lives goes on, and one that does not is made
  // again under the page that is open. One that was ended by hand stays ended.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    // This applies to remote and desktop writers too, before resume probing. A
    // change of several steps must not stop half way because of a click
    // somewhere else.
    _workGoesOn(AppWindow.goesOn(state));
    if (!appInSight(state)) _scenes.closeReviews();
    if (state != AppLifecycleState.resumed) {
      // A window that only lost the focus keeps a latched talkback.
      state == AppLifecycleState.inactive
          ? _settings.cancelTalkback()
          : _settings.letGoTalkback();
      _mixer.midi.release();
    }
    if (state == AppLifecycleState.hidden ||
        state == AppLifecycleState.paused) {
      _pointers.release();
      widget.store.cancelGainFaders();
      widget.store.sendWaitingEdits();
      widget.store.savePrepared();
    }
    if (state == AppLifecycleState.resumed) _conn.resumeDiscovery();
    _away = !appInSight(state);
    widget.store.inSight = !_away;
    _restWhenAway();
    if (state == AppLifecycleState.paused) {
      unawaited(_saveView());
    }
    if (_away) {
      _wasAway = true;
    } else if (state == AppLifecycleState.resumed && _wasAway) {
      _wasAway = false;
      _checkConnection();
    }
  }

  /// The app shows again, or the network is another one.
  void _checkConnection() {
    if (!mounted || widget.desktop != null) return;
    if (widget.api case final RemoteHost host) {
      host.wake();
    } else {
      _conn.checkConnection();
    }
  }

  // Meter cadence and peak behavior follow the Appearance prefs.

  void _onPrefs() {
    if (!mounted) return;
    _applyMeterTuning();
    // Most choices do not change it, and a new timer puts off the next look at
    // the mixer.
    if (_loopMs != _loopEvery) _restartLoop();
    setState(() {});
  }

  void _applyMeterTuning() {
    final prefs = PrefsService.instance;
    MeterTuning.peakHoldMs = prefs.peakHold * 1000;
    MeterTuning.holdClips = prefs.holdClips;
  }

  /// The app is in the background of a phone or browser, or the screen is off.
  bool _resting = false;

  /// Nobody sees the meters then, so none are sent and the loop only keeps up
  /// with the mixer. Pages are right when they show again, without a reload.
  /// A window on a computer goes on: its controllers and recorder need it. So
  /// does a recorder in use, and it rests as soon as that ends.
  void _restWhenAway() {
    final resting =
        _away &&
        !_recorderUsed &&
        !_midiUsed &&
        widget.desktop == null &&
        (kIsWeb ||
            defaultTargetPlatform == TargetPlatform.android ||
            defaultTargetPlatform == TargetPlatform.iOS);
    if (_resting == resting) return;
    _resting = resting;
    if (!resting) _waitForLevels();
    unawaited(_tellQuiet());
    if (_shellLoop?.isActive != true) return;
    _restartLoop();
    if (!resting) unawaited(_tick());
  }

  /// The page shows levels from before a sleep. Nobody can grab them until they
  /// have been read again.
  final _oldLevels = ValueNotifier(false);

  /// It takes long enough to say why the page takes no touch.
  bool _tellsOld = false;
  final _oldFor = Stopwatch();
  final _backFor = Stopwatch();

  /// The answers there were before the engine heard that somebody looks again.
  /// What it knows about the sleep comes before the next one.
  int? _hellosBefore;

  void _waitForLevels() {
    final engine = widget.store.engine;
    if (!engine.connected || engine.driver == 'sim') return;
    _hellosBefore = engine.hellos;
    _backFor
      ..reset()
      ..start();
    _oldLevels.value = true;
  }

  void _followLevels() {
    final engine = widget.store.engine;
    if (_hellosBefore case final before?
        when engine.hellos != before ||
            !engine.connected ||
            widget.store.hostLost ||
            _backFor.elapsed > const Duration(seconds: 3)) {
      _hellosBefore = null;
      _backFor.stop();
    }
    final old = _hellosBefore != null || engine.connected && engine.unread;
    _oldLevels.value = old;
    if (old) {
      _oldFor.start();
    } else {
      _oldFor
        ..stop()
        ..reset();
    }
    final tells = _oldFor.elapsed > const Duration(milliseconds: 300);
    if (tells != _tellsOld) setState(() => _tellsOld = tells);
  }

  Widget _onceRead(Widget page) => ValueListenableBuilder(
    valueListenable: _oldLevels,
    builder: (context, old, page) => AbsorbPointer(
      absorbing: old && _mixerPages.contains(_tab),
      child: page,
    ),
    child: page,
  );

  /// The recorder of a host does not need this device.
  bool get _recorderUsed =>
      widget.api is! RemoteHost &&
      const {'recording', 'playing'}.contains(_recorder.state['transport']);

  /// A control surface goes on moving the mixer.
  bool get _midiUsed => _mixer.midi.on && _mixer.midi.input != null;

  /// The page of another computer is over this one. What the engine here says
  /// is still read, so that nothing piles up, but without meters.
  bool _covered = false;

  bool _toldQuiet = false;

  /// The connection to the host that was told. A new one starts with meters.
  int? _quietSession;

  /// The loop asks again when it could not be sent.
  Future<void> _tellQuiet() async {
    if (widget.api case final SessionEngineApi api
        when api.polledSession != _quietSession) {
      _quietSession = api.polledSession;
      _toldQuiet = false;
    }
    final quiet = _resting || _covered;
    if (_toldQuiet == quiet) return;
    _toldQuiet = quiet;
    if (!await widget.store.setQuiet(quiet) && _toldQuiet == quiet) {
      _toldQuiet = !quiet;
    }
  }

  int? _loopMs;
  int get _loopEvery => _resting || _covered
      ? 1000
      // A page waits for what the mixer sends.
      : _viewWait.isRunning || _conn.probing
      ? 20
      : (1000 / PrefsService.instance.meterRate).round().clamp(16, 250);

  /// The loop runs faster while a page waits.
  void _keepPace() {
    if (mounted && _shellLoop?.isActive == true && _loopMs != _loopEvery) {
      _restartLoop();
    }
  }

  void _restartLoop() {
    _shellLoop?.cancel();
    if (_desktopQuitting) return;
    final ms = _loopMs = _loopEvery;
    _shellLoop = Timer.periodic(Duration(milliseconds: ms), (_) => _tick());
  }

  Future<void> _tick() async {
    if (_desktopQuitting) return;
    try {
      // First: a mixer in trouble must not hide the key that stops the inserts.
      _plugins?.tick();
      _remoteStop?.tick();
      if (_host != null) {
        _recorder.tick(workspaceOpen: !_showStart && _tab == AppTab.recorder);
      }
      _restWhenAway();
      ScreenAwake.instance.use(
        this,
        // A hidden window keeps no screen on for a mixer that is not there.
        widget.store.engine.connected ||
            !_away && (!_showStart || _lastView != null),
      );
      unawaited(_tellQuiet());
      await widget.store.pollMeters();
      if (_covered) return;
      _settings.pollTalkback();
      _monitor.poll();
      _fx.syncMeters();
      if (mounted && !_showStart) {
        unawaited(_mixer.midi.tick());
      }
      _conn.tick();
      _followHeld();
      if (mounted) BrowserPlace.instance?.show(_place);
      _openOffline();
      _keepPace();
      if (_personalMix.look() && mounted) setState(() {});
      final waiting = _personalMix.waiting;
      _viewWait.isRunning || waiting || _hostRole != null
          ? _followView()
          : _updateViewNote();
      if (_mixWaited != waiting && mounted) setState(() => _mixWaited = waiting);
      final lifecycle = WidgetsBinding.instance.lifecycleState;
      _conn.look(
        enabled:
            (_lastView != null && _viewFailed || _startWaits) &&
            appInSight(lifecycle),
        found: () {
          if (_lastView != null) return _retryView();
          // Something else may have been touched since it was asked.
          if (_startWaits) {
            _conn.probe(_conn.lastProbe!, mixerType: _conn.lastMixerType);
          }
        },
      );
      _lookForHost();
      if (widget.api is HostTransport) {
        if (_tab == AppTab.channel) _followPluginTrack();
      }
      _joinHost?.tick();
      _tellWaiting();
      _liveHelp.tick(
        inUse: !_showStart && !_personalMix.active && !_resting,
      );
      if (mounted && _tab == AppTab.debug) _debug.captureFrame();
      if (mounted && _tab == AppTab.consoleControls) _consoleControls.poll();
    } catch (_) {
      // A transport hiccup must not crash the shell loop.
    } finally {
      // Also after a failed poll, or the page would take no touch for longer.
      if (mounted) _followLevels();
    }
  }

  void _addressTyped(String place) {
    if (mounted && !_showStart && !_choosingRole) _openTyped(place);
  }

  void _followPluginTrack() {
    final store = widget.store;
    final strip = store.engine.strips
        .where((strip) => strip.key == store.stripKey)
        .firstOrNull;
    _pluginTrack.value = strip == null
        ? null
        : _plugins?.trackOf(_recorder.state, _recorder.takes, strip.ch);
  }

  @override
  void dispose() {
    ScreenAwake.instance.use(this, false);
    final browser = BrowserPlace.instance;
    if (browser?.onAsked == _addressTyped) browser?.onAsked = null;
    widget.desktop?.detach(this);
    widget.store.removeListener(_updateDesktopStatus);
    _recorder.removeListener(_updateDesktopStatus);
    WidgetsBinding.instance.removeObserver(this);
    widget.store.fingersDown = null;
    widget.store.beforeLoss = null;
    widget.store.letGo = null;
    _hold.dispose();
    FocusManager.instance.removeLateKeyEventHandler(_escape);
    _undoKeys.dispose();
    _pointers.dispose();
    WifiNet.unwatch(_checkConnection);
    if (widget.api case final RemoteHost host) {
      host.removed.removeListener(_onSignedOut);
    }
    widget.store.removeListener(_watchColdReconnect);
    _shellLoop?.cancel();
    PrefsService.instance.removeListener(_onPrefs);
    widget.store.removeListener(_syncChannelFocus);
    widget.store.removeListener(_tellLibraryNotice);
    _sharedSelection.dispose();
    _conn.removeListener(_followView);
    _conn.loadProgress.removeListener(_updateViewNote);
    _views.dispose();
    _lastView?.dispose();
    _ownStatus.dispose();
    _oldLevels.dispose();
    _mixer.dispose();
    _channelFocus.dispose();
    _fxReadout.dispose();
    _conn.dispose();
    _routing.dispose();
    _prepared.dispose();
    _scenes.dispose();
    _liveHelp.dispose();
    _monitor.dispose();
    _settings.dispose();
    _fx.dispose();
    _debug.dispose();
    _consoleControls.dispose();
    _recorderButtons.dispose();
    _plugins?.dispose();
    _remoteStop?.dispose();
    _pluginTrack.dispose();
    _recorderPlace.dispose();
    _recorder.dispose();
    openedJoinLink.removeListener(_takeJoinLink);
    _joinHost?.dispose();
    _pageWindows?.dispose();
    super.dispose();
  }

  bool _serverConnecting = false;
  String? _serverConnectionError;
  String _serverAddress = '';

  /// Counts the attempts. One that was left opens nothing when it ends.
  int _serverRun = 0;

  /// On the way to the host that this device mixed with, under its last view.
  bool _joining = false;

  Future<void> _connectServer(String address) async {
    if (_serverConnecting) return;
    final run = ++_serverRun;
    bool left() => !mounted || run != _serverRun;
    setState(() {
      _serverConnecting = true;
      _serverAddress = address;
      _serverConnectionError = null;
    });
    if (_joining) _updateViewNote();
    try {
      final prefs = await SharedPreferences.getInstance();
      final server = await _inspectServer(RemoteHost.parseAddress(address));
      final endpoint = server.endpoint;
      if (!mounted || left()) return;
      if (server.identityChanged) {
        final trust = await showConsoleDialog<bool>(
          context,
          builder: (context) => ConsoleDialog(
            title: 'Another computer?',
            content: Text(
              'The computer at ${server.endpoint.host} is not the one this device knows. Continue only if OpenFader was installed again there.',
            ),
            actions: consoleDialogActions(
              context,
              confirmLabel: 'Trust this computer',
              danger: true,
              onConfirm: () => Navigator.pop(context, true),
            ),
          ),
        );
        if (left()) return;
        if (trust != true) return _endJoining();
      }
      final key = RemoteHost.deviceKey(server.fingerprint);
      final RemoteHost? host;
      if (prefs.getString(key) case final token?) {
        host = await RemoteHost.resume(
          endpoint,
          fingerprint: server.fingerprint,
          token: token,
        );
        if (host == null) {
          // Signing in now could give it other rights without being asked.
          await _forgetServer(server.fingerprint, '$endpoint');
          return;
        }
      } else {
        host = await _authenticateServer(server);
      }
      if (left()) return await host?.disconnect();
      if (host == null) return _endJoining();
      await _openServer(host, left);
    } catch (error) {
      if (!left()) {
        setState(
          () => _serverConnectionError =
              'Could not connect. ${_hostProblem(error)}',
        );
      }
    } finally {
      if (run == _serverRun) {
        _serverConnecting = false;
        if (_joining) _updateViewNote();
      }
      _takeJoinLink();
    }
  }

  /// Gives up a connection that is on its way.
  void _cancelServer() {
    if (!_serverConnecting) return;
    setState(() {
      _serverRun++;
      _serverConnecting = false;
      _serverConnectionError = null;
    });
  }

  static String _hostProblem(Object error) {
    final said = plainError(
      error,
      fallback: 'No OpenFader answered at that address.',
    );
    return noAnswer(error) || RegExp(r'(address|network)\.$').hasMatch(said)
        ? '$said Check that OpenFader is open there.'
        : said;
  }

  /// Asks who is at [endpoint]. When it is not the computer that was there
  /// before, that one can have a new address.
  Future<RemoteServer> _inspectServer(Uri endpoint) async {
    final prefs = await SharedPreferences.getInstance();
    final known = prefs.getString(RemoteHost.pinKey(endpoint));
    RemoteServer? server;
    Object? failure;
    try {
      server = await RemoteHost.inspect(
        '$endpoint',
        trustedFingerprint: known,
      );
      if (!server.identityChanged) return server;
    } catch (error) {
      failure = error;
    }
    if (await _movedTo(endpoint, known) case final moved?) {
      return RemoteHost.inspect('$moved', trustedFingerprint: known);
    }
    return server ?? (throw failure!);
  }

  /// The new address of the computer that was at [endpoint]. Only one that
  /// proves its [fingerprint] counts, whatever it is called.
  Future<Uri?> _movedTo(Uri endpoint, String? fingerprint) async {
    if (kIsWeb || fingerprint == null || !mounted) return null;
    final others = [
      for (final other in await _conn.computersNearby())
        if (other != endpoint) other,
    ];
    final moved = await RemoteHost.proven(others, fingerprint);
    if (moved != null) await _noteMove(endpoint, moved, fingerprint);
    return moved;
  }

  /// Everything kept for the old address goes on at the new one.
  Future<void> _noteMove(Uri from, Uri to, String fingerprint) async {
    final before = '$from', addr = '$to';
    final prefs = PrefsService.instance;
    try {
      await (await SharedPreferences.getInstance()).setString(
        RemoteHost.pinKey(to),
        fingerprint,
      );
      await RecentMixers.instance.move(before, addr);
      await prefs.moveLast(before, addr);
      if (prefs.lastMixerAddr == before) {
        await RecentMixers.rememberLastConnection(
          addr,
          MixerType.server.driver,
        );
        await prefs.setLastMixerAddr(addr);
      }
      await LastViews.forget(before);
    } catch (_) {
      // It is connected all the same, and the next start searches again.
    }
  }

  /// To the list of mixers, instead of the last view of a host.
  void _endJoining() {
    if (!_joining) return;
    _joining = false;
    _dropView();
    if (!_showStart) _openConnectionsHome();
  }

  /// The host has removed this device, so its key is of no use any more.
  Future<void> _forgetServer(
    String fingerprint,
    String address, {
    bool joined = true,
  }) async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(RemoteHost.deviceKey(fingerprint));
    await LastViews.forget(address);
    // The next start would sign in without the code, with other rights.
    await PrefsService.instance.setReconnectArmed(false);
    if (!mounted) return;
    _endJoining();
    setState(
      () => _serverConnectionError = joined
          ? 'The computer removed this device. Join again.'
          : 'The computer signed this device out. Connect again.',
    );
  }

  /// Until the user has left it. A join link can lead on to another server.
  Future<void> _openServer(RemoteHost first, [bool Function()? left]) async {
    RemoteHost? next = first;
    while (next != null) {
      next = await _showServer(next, left);
    }
  }

  /// Owns [host] and gives the server that takes its place, if any.
  Future<RemoteHost?> _showServer(
    RemoteHost host, [
    bool Function()? left,
  ]) async {
    AppStore? remoteStore;
    try {
      final endpoint = host.endpoint;
      final prefs = await SharedPreferences.getInstance();
      if (!await prefs.setString(
        RemoteHost.pinKey(endpoint),
        host.fingerprint,
      )) {
        throw StateError('The computer could not be saved here. Try again.');
      }
      final id = await host.boot();
      remoteStore = AppStore(host, id);
      final views = LastViewRecorder(remoteStore, joined: true);
      await remoteStore.attach(id);
      if (remoteStore.transportError.isNotEmpty) {
        throw StateError(remoteStore.transportError);
      }
      remoteStore.setOnline(true);
      await remoteStore.pollMeters();
      if (remoteStore.transportError.isNotEmpty) {
        throw StateError(remoteStore.transportError);
      }
      if (!mounted || left?.call() == true) return null;
      final prefsService = PrefsService.instance;
      final saved = RecentMixers.instance.items.any(
        (entry) => entry.addr == endpoint.toString() &&
            entry.name.isNotEmpty &&
            entry.name != 'OpenFader server',
      );
      await RecentMixers.instance.remember(
        host.name.isEmpty && !saved ? MixerType.server.label : host.name,
        endpoint.toString(),
        driver: MixerType.server.driver,
      );
      await RecentMixers.rememberLastConnection(
        endpoint.toString(),
        MixerType.server.driver,
      );
      await prefsService.setLastMixerAddr(endpoint.toString());
      await prefsService.setReconnectArmed(true);
      if (!mounted || left?.call() == true) return null;
      // The same message can come again after this.
      setState(() => _serverConnectionError = null);
      _covered = true;
      unawaited(_tellQuiet());
      _restartLoop();
      host.nearby = () async =>
          _away || !mounted ? const [] : await _conn.computersNearby();
      host.moved = (before) =>
          unawaited(_noteMove(before, host.endpoint, host.fingerprint));
      // The server page goes on with the same view, in the same place.
      final view = _lastView, progress = _viewStatus.progress.value;
      _lastView = null;
      _joining = false;
      _setViewStatus(null);
      final route = _ServerRoute(
        still: view != null,
        builder: (_) => AppShell(
          api: host,
          store: remoteStore!,
          isRealEngine: true,
          views: views,
          lastView: view,
          progress: progress,
        ),
      );
      final navigator = Navigator.of(context);
      void leave() {
        if (!host.removed.value || !route.isActive) return;
        // Whatever is open above it belongs to it too.
        navigator.popUntil((r) => r == route || r.isFirst);
        if (route.isCurrent) navigator.pop();
      }

      host.removed.addListener(leave);
      final next = await navigator.push(route);
      host.removed.removeListener(leave);
      // Until then the page would report that its server is gone.
      await route.completed;
      if (host.removed.value) {
        await _forgetServer(
          host.fingerprint,
          '${host.endpoint}',
          joined: host.deviceToken != null,
        );
      }
      return next;
    } finally {
      remoteStore?.dispose();
      await host.disconnect();
      final covered = _covered;
      _covered = false;
      if (mounted) {
        if (covered) _waitForLevels();
        unawaited(_tellQuiet());
        _restartLoop();
      }
    }
  }

  bool _joinAsked = false;

  /// The shell on top answers. One below it is still busy with its server.
  void _takeJoinLink() {
    final text = openedJoinLink.value;
    if (text == null ||
        !mounted ||
        _serverConnecting ||
        _joinAsked ||
        ModalRoute.of(context)?.isActive == false) {
      return;
    }
    openedJoinLink.value = null;
    _joinAsked = true;
    unawaited(
      _answerJoinLink(text).whenComplete(() {
        _joinAsked = false;
        _takeJoinLink();
      }),
    );
  }

  Future<void> _answerJoinLink(String text) async {
    void say(String message, {bool problem = true}) {
      if (!mounted) return;
      showConsoleNotice(
        context,
        ConsoleNotice(message, icon: Icons.qr_code_2, problem: problem),
      );
    }

    if (kIsWeb) return say('Open this link in the app.');
    final JoinLink link;
    try {
      link = JoinLink.parse(text);
    } on FormatException catch (error) {
      return say(error.message);
    }
    if (_personalMix.active) return say('Leave your mix before you join.');
    final here = widget.api;
    final again =
        here is RemoteHost && here.fingerprint == link.fingerprint;
    if (again && here.deviceToken != null) {
      // Joining again would give this device other rights.
      return say('This device has already joined.', problem: false);
    }
    final prefs = await SharedPreferences.getInstance();
    final endpoints = [
      for (final address in link.hosts)
        if (link.endpoint(address) case final endpoint
            when (prefs.getString(RemoteHost.pinKey(endpoint)) ??
                    link.fingerprint) ==
                link.fingerprint)
          endpoint,
    ];
    if (endpoints.isEmpty) {
      return say('Another computer is known at that address. Tap Add manually.');
    }
    if (!mounted) return;
    final host = await showJoinDialog<RemoteHost>(
      context,
      link: link,
      leaving: again
          ? null
          : here is RemoteHost
          ? here.endpoint.host
          : _conn.isConnected && !_mixer.noMixer
          ? _mixer.connectionDisplayName
          : null,
      name: _deviceName,
      onJoin: (name) => _join(link, endpoints, prefs, name),
      onDrop: (host) => unawaited(host.disconnect()),
    );
    if (host == null) return;
    if (!mounted) return host.disconnect();
    if (here is RemoteHost) {
      final route = ModalRoute.of(context);
      Navigator.of(context)
        ..popUntil((other) => other == route)
        ..pop(host);
      return;
    }
    final run = ++_serverRun;
    bool left() => !mounted || run != _serverRun;
    setState(() {
      _serverConnecting = true;
      _serverAddress = '${host.endpoint}';
    });
    try {
      await _openServer(host, left);
    } catch (error) {
      if (!left()) say('Could not join. ${_hostProblem(error)}');
    } finally {
      if (run == _serverRun) _serverConnecting = false;
    }
  }

  /// A device that the host knows keeps its role and does not use the code.
  Future<RemoteHost> _join(
    JoinLink link,
    List<Uri> endpoints,
    SharedPreferences prefs,
    String name,
  ) async {
    final key = RemoteHost.deviceKey(link.fingerprint);
    if (prefs.getString(key) case final token?) {
      for (final endpoint in endpoints) {
        final RemoteHost? known;
        try {
          known = await RemoteHost.resume(
            endpoint,
            fingerprint: link.fingerprint,
            token: token,
          );
        } catch (_) {
          continue; // Not at this address.
        }
        if (known != null) return known..name = link.name;
        await prefs.remove(key);
        break;
      }
    }
    final host = await RemoteHost.join(
      endpoints,
      fingerprint: link.fingerprint,
      secret: link.secret,
      name: name,
    );
    await PrefsService.instance.setJoinName(name).catchError((_) {});
    if (host.deviceToken case final token?) {
      await prefs.setString(key, token);
      await prefs.remove(RemoteHost.signInKey(link.fingerprint));
    }
    return host..name = link.name;
  }

  /// What a host calls this device in its list.
  String get _deviceName => switch (PrefsService.instance.joinName) {
    '' => RemoteHost.deviceName,
    final name => name,
  };

  /// The devices that the user was told about. One that sleeps and comes back
  /// is not told again.
  final _toldDevices = <String>{};

  /// The connected devices that the user of this computer can decide about.
  List<WaitingDevice> get _waitingHere => _onAddDevice == null
      ? const []
      : [
          for (final device in _joinHost!.waiting)
            if (device.connected) device,
        ];

  List<WaitingDevice> _seenWaiting = const [];
  void _deviceWaits() {
    final now = _joinHost?.waiting ?? const [];
    if (!mounted || listEquals(now, _seenWaiting)) return;
    setState(() => _seenWaiting = now);
  }

  /// From the shell loop, so that what came under a page or a dialog is told
  /// once that has closed.
  void _tellWaiting() {
    final host = _joinHost;
    if (host == null || !mounted) return;
    if (host.waiting.isEmpty && _toldDevices.isEmpty) return;
    _toldDevices.retainAll([for (final device in host.waiting) device.id]);
    final here = _waitingHere;
    final fresh = [
      for (final device in here)
        if (!_toldDevices.contains(device.id)) device,
    ];
    // Not over the page that has the list, or over a dialog.
    if (fresh.isEmpty ||
        _reviewing ||
        ModalRoute.of(context)?.isCurrent == false) {
      return;
    }
    _toldDevices.addAll([for (final device in fresh) device.id]);
    showConsoleNotice(
      context,
      ConsoleNotice(
        here.length == 1
            ? '${here.single.name ?? 'A device'} waits for access.'
            : '${here.length} devices wait for access.',
        icon: Icons.phonelink_lock,
        action: 'Choose',
        onAction: () => _reviewDevices(fresh.first.id),
      ),
    );
  }

  bool _reviewing = false;

  /// Opens what a device that waits may do, [first] before the others. The next
  /// one follows until one is left undecided.
  Future<void> _reviewDevices([String? first]) async {
    final host = _joinHost;
    if (host == null || _reviewing) return;
    _reviewing = true;
    try {
      for (var any = false; mounted; any = true) {
        final view = await host.readAccess();
        if (!mounted || view == null) break;
        final waiting = [
          for (final client in view.clients)
            if (client.waiting && client.connections > 0) client,
        ];
        if (waiting.isEmpty) {
          if (!any) {
            showConsoleNotice(
              context,
              const ConsoleNotice(
                'No device is waiting now.',
                icon: Icons.phonelink_lock,
              ),
            );
          }
          return;
        }
        final client = waiting.firstWhere(
          (client) => client.id == first,
          orElse: () => waiting.first,
        );
        _toldDevices.add(client.id);
        var decided = false;
        await RemoteClientAccess.edit(
          context,
          view,
          client,
          onApply: (edit) async {
            await host.applyAccess(edit);
            decided = host.error == null;
          },
        );
        if (!decided) break;
      }
    } finally {
      _reviewing = false;
    }
    if (!mounted) return;
    if (host.error case final error?) {
      showConsoleNotice(
        context,
        ConsoleNotice(error, icon: Icons.phonelink_lock, problem: true),
      );
    }
  }

  /// The computer that can give this device access, or null for a host.
  String? get _givesAccess => switch (widget.api) {
    RemoteHost(:final name) => name.isEmpty ? 'the computer you joined' : name,
    _ => null,
  };

  /// What waits for somebody: a device here, or this one at its host.
  BarActivity? _access(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final waiting = _waitingHere;
    if (waiting.isNotEmpty) {
      return (
        label: waiting.length == 1
            ? 'Device waiting'
            : '${waiting.length} devices waiting',
        icon: Icons.phonelink_lock,
        color: palette.amber,
        onOpen: _reviewDevices,
      );
    }
    final host = _givesAccess;
    if (host == null || widget.store.engine.clientPolicy?.viewOnly != true) {
      return null;
    }
    return (
      label: 'View only',
      icon: Icons.visibility_outlined,
      color: palette.mutedText,
      onOpen: () => showConsoleNotice(context, viewOnlyNotice(host)),
    );
  }

  Future<void> _addDevice() async {
    StripsAsked? answer;
    while (true) {
      if (!mounted) return;
      final shown = answer;
      final page = MaterialPageRoute<StripsAsked>(
        builder: (_) => JoinHostPage(
          store: _joinHost!,
          onStrips: _stripsShown,
          answer: shown,
        ),
      );
      final asked = await Navigator.of(context).push(page);
      if (asked == null || !mounted) return;
      final (tab, start) = (_tab, _showStart);
      _go(AppTab.mixer);
      final chosen = await _mixer.choice.ask(
        from: asked.from,
        chosen: asked.chosen,
      );
      if (!mounted) return;
      if (tab != _tab || start != _showStart) {
        _leaveTab();
        setState(() {
          _tab = tab;
          _showStart = start;
        });
      }
      answer = asked.answered(chosen ?? asked.chosen);
      // Its code ends as it goes, so the next page has to come after it.
      await page.completed;
      await WidgetsBinding.instance.endOfFrame;
    }
  }

  /// Whether the mixer tab has strips to tap.
  bool get _stripsShown =>
      _mixer.connected &&
      _lastView == null &&
      !_mixer.edit.active &&
      _frontOfHouseRun == _conn.connectionRun &&
      widget.store.engine.strips.isNotEmpty;

  /// Null where this device is no host, or its user may not share it.
  VoidCallback? get _onAddDevice =>
      _joinHost == null ||
          widget.store.blockedAccess.isNotEmpty ||
          _personalMix.active
      ? null
      : _addDevice;

  /// Signs in as the same device as the last time, so its rights stay.
  Future<RemoteHost> _signIn(RemoteServer server, [String? password]) async {
    final prefs = await SharedPreferences.getInstance();
    final key = RemoteHost.signInKey(server.fingerprint);
    final host = await RemoteHost.connect(
      server,
      password: password,
      name: _deviceName,
      kept: prefs.getString(key),
      trustIdentityChange: server.identityChanged,
    );
    if (host.signInToken case final token?) await prefs.setString(key, token);
    return host;
  }

  Future<RemoteHost?> _authenticateServer(RemoteServer server) async {
    if (!server.passwordRequired) return _signIn(server);
    final password = TextEditingController();
    var pending = false;
    String? error;
    try {
      return await showConsoleDialog<RemoteHost>(
        context,
        barrierDismissible: false,
        builder: (dialogContext) => StatefulBuilder(
          builder: (context, update) {
            Future<void> connect() async {
              if (pending) return;
              update(() {
                pending = true;
                error = null;
              });
              try {
                final host = await _signIn(server, password.text);
                if (dialogContext.mounted) {
                  Navigator.pop(dialogContext, host);
                } else {
                  await host.disconnect();
                }
              } catch (failure) {
                if (dialogContext.mounted) {
                  update(() {
                    error = _hostProblem(failure);
                    pending = false;
                  });
                }
              }
            }

            return PopScope(
              canPop: !pending,
              child: ConsoleDialog(
                title: 'Password',
                content: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text('Enter the password for ${server.endpoint.host}.'),
                    TextField(
                      controller: password,
                      autofocus: true,
                      obscureText: true,
                      enabled: !pending,
                      enableSuggestions: false,
                      autocorrect: false,
                      textInputAction: TextInputAction.go,
                      decoration: InputDecoration(
                        labelText: 'Password',
                        helperText: ' ',
                        errorText: error,
                        errorMaxLines: 4,
                      ),
                      onSubmitted: (_) => connect(),
                    ),
                  ],
                ),
                actions: consoleDialogActions(
                  dialogContext,
                  canCancel: !pending,
                  confirmLabel: pending ? 'Connecting…' : 'Connect',
                  onConfirm: pending ? null : connect,
                ),
              ),
            );
          },
        ),
      );
    } finally {
      password.dispose();
    }
  }

  void _leaveTab() {
    if (_tab == AppTab.recorder) _seenEnd = _recorder.state['capture_error'];
    _settings.cancelTalkback();
    _mixer.midi.release();
    _channelFocus.value = null;
    _fxReadout.value = null;
    _fxReadoutSession = null;
  }

  void _go(AppTab t) {
    if (_personalMix.active) return;
    if (t == AppTab.connect) {
      _settingsPlace.open(SettingsSection.connections);
      t = AppTab.settings;
    }
    if (t != _tab) _leaveTab();
    if (t != AppTab.channel) _mixer.choice.closeSettings();
    if (t == AppTab.scenes) widget.store.refreshLocalLibrary();
    setState(() {
      if (t == AppTab.settings && _tab != AppTab.settings) {
        _prevTab = _tab;
      }
      _tab = t;
      if (t != AppTab.settings) _showStart = false;
      _resumeKnown();
    });
    _rememberPage();
  }

  void _openConnectionsHome() {
    _frontOfHouseRun = null;
    _leftRun = _conn.connectionRun;
    _scenes.closeReviews();
    _leaveTab();
    setState(() {
      _tab = AppTab.mixer;
      _showStart = true;
    });
  }

  Future<void> _openServerBrowser(String address) async {
    final uri = Uri.tryParse(address);
    if (uri == null ||
        uri.scheme != 'http' ||
        uri.host.isEmpty ||
        uri.userInfo.isNotEmpty ||
        uri.hasQuery ||
        uri.hasFragment) {
      return;
    }
    try {
      if (!await launchUrl(uri, mode: LaunchMode.externalApplication)) {
        throw StateError('Could not open the browser.');
      }
    } catch (_) {
      if (mounted) {
        showConsoleFeedback(context, 'Could not open the browser.');
      }
    }
  }

  Future<void> _leaveServer() async {
    if (widget.api case final RemoteHost remote) {
      if (kIsWeb) {
        try {
          await remote.disconnect();
        } catch (_) {
          // Reload still provides sign-in when the server is unreachable.
        }
        reloadBrowserSession();
      } else if (mounted) {
        Navigator.of(context).pop();
      }
    }
  }

  final _settingsPlace = SettingsPlace();
  final _recorderPlace = RecorderPlace();

  bool get _atConnections =>
      _tab == AppTab.settings &&
      _settingsPlace.isAt(SettingsSection.connections);

  void _openDisplaySettings() {
    Navigator.of(context).push<void>(
      MaterialPageRoute<void>(
        builder: (context) {
          void close() => Navigator.of(context).pop();
          return U4SettingsPage(
            store: _settings,
            displayOnly: true,
            onClose: close,
            onOpenMixer: close,
          );
        },
      ),
    );
  }

  void _openSettings(SettingsSection? section) {
    if (section != null) _settingsPlace.open(section);
    _go(AppTab.settings);
  }

  /// The host gave this device mixes, so there is no other role to choose.
  bool get _assignedMix =>
      widget.api is RemoteHost &&
      (_personalMix.rightsUnknown ||
          _personalMix.assigned &&
              (!_personalMix.allRead ||
                  _personalMix.halfMix ||
                  _personalMix.choices.isNotEmpty));

  bool _enterMix(MonitorChoice choice) {
    if (!_personalMix.enter(choice)) return false;
    _rememberRole(choice.id);
    setState(() {});
    return true;
  }

  bool _openingMix = false;
  void _openOnlyMix() {
    // Without a mix of its own there is nothing to ask a musician.
    bool none() =>
        !_personalMix.active &&
        _choosingRole &&
        _hostRole == null &&
        widget.api is RemoteHost &&
        widget.store.engine.clientPolicy?.role == 'musician' &&
        _personalMix.none;
    if (!_openingMix && none()) {
      _openingMix = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        _openingMix = false;
        if (mounted && none()) {
          setState(() => _frontOfHouseRun = _conn.connectionRun);
        }
      });
      return;
    }
    bool only() =>
        !_personalMix.active &&
        _choosingRole &&
        _assignedMix &&
        !_personalMix.rightsUnknown &&
        _personalMix.allRead &&
        !_personalMix.halfMix &&
        _personalMix.choices.length == 1;
    if (_openingMix || !only()) return;
    _openingMix = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _openingMix = false;
      if (mounted && only()) _enterMix(_personalMix.choices.single);
    });
  }

  /// Whether nobody has said in this connection how this device mixes.
  bool get _roleOpen =>
      _tab == AppTab.mixer && _frontOfHouseRun != _conn.connectionRun;

  /// One that only looks at the mixer is not asked before it has access.
  bool get _choosingRole =>
      _roleOpen &&
      (widget.api is! RemoteHost ||
          widget.store.engine.clientPolicy?.viewOnly != true);

  void _leaveRoleChoice() => widget.api is RemoteHost
      ? unawaited(_leaveServer())
      : _openConnectionsHome();

  /// One step of the system Back: closes what is open, then returns to the
  /// mixer. From there the app goes to the background and stays connected.
  /// Dialogs and menus are routes of their own and close before this.
  void _systemBack() {
    // Settings takes its own steps through its pages.
    if (_tab == AppTab.settings) return;
    if (_recorderOpen && _recorderPlace.back()) return;
    if (_showStart || _personalMix.active) {
      unawaited(AppWindow.toBackground());
    } else if (_choosingRole) {
      _leaveRoleChoice();
    } else if (_tab != AppTab.mixer) {
      _go(AppTab.mixer);
    } else if (_mixer.edit.active) {
      if (_mixer.edit.tab != null) {
        _mixer.edit.open(null);
      } else {
        unawaited(cancelLayoutEdit(context, _mixer));
      }
    } else if (_mixer.choice.active) {
      _mixer.choice.stop();
    } else if (_mixer.spill != null) {
      _mixer.endSpill();
    } else if (_mixer.gainOnFaders) {
      _mixer.endGain();
    } else {
      unawaited(AppWindow.toBackground());
    }
  }

  /// Escape on a page does what the back key does, but never leaves the mixer.
  /// Dialogs, menus and text fields have used it before this.
  KeyEventResult _escape(KeyEvent event) {
    if (event is! KeyDownEvent ||
        event.logicalKey != LogicalKeyboardKey.escape ||
        ConsoleFocus.isUsed(event) ||
        ConsoleFocus.typing ||
        !mounted ||
        ModalRoute.of(context)?.isCurrent == false) {
      return KeyEventResult.ignored;
    }
    final here = _tab == AppTab.settings
        ? true
        : _showStart || _personalMix.active
        ? false
        : _choosingRole ||
              _tab != AppTab.mixer ||
              _mixer.edit.active ||
              _mixer.choice.active ||
              _mixer.spill != null ||
              _mixer.gainOnFaders;
    if (!here) return KeyEventResult.ignored;
    unawaited(Navigator.of(context).maybePop());
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => PopScope(
    // The browser keeps its own way out of the connection screen.
    canPop: kIsWeb && _showStart && _tab != AppTab.settings,
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop) _systemBack();
    },
    child: _withStopBar(_screen(context)),
  );

  /// The toolbar has the key to stop live inserts. Where it is not on screen
  /// a bar takes its place.
  Widget _withStopBar(Widget screen) {
    final stop = _insertStop;
    if (stop == null) return screen;
    final recorderHasKey = RecorderPage.hasStopKey(context);
    return StopOverDialogs(
      live: stop.live,
      stopKey: stop.stopKey,
      child: ListenableBuilder(
        // Every change of the personal mix comes with one of the connection or a
        // rebuild of the shell.
        listenable: Listenable.merge([stop.changes, _mixer, _conn]),
        child: Expanded(child: screen),
        builder: (context, screen) => Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (stop.shown &&
                !_toolbarHasStop(context) &&
                !(recorderHasKey && _recorderOpen))
              Material(
                key: const ValueKey('stop live inserts'),
                color: ConsolePalette.of(context).background,
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(
                    AppDesign.spaceMd,
                    AppDesign.spaceSm,
                    AppDesign.spaceMd,
                    0,
                  ),
                  child: stop.stopBar(),
                ),
              )
            else
              const SizedBox.shrink(key: ValueKey('stop live inserts')),
            screen!,
          ],
        ),
      ),
    );
  }

  bool get _recorderOpen =>
      _tab == AppTab.recorder &&
      !_showStart &&
      !_personalMix.active &&
      !_choosingRole;

  /// A narrow toolbar would have no readout left beside the key.
  bool _toolbarHasStop(BuildContext context) =>
      _toolbarOpen &&
      (_sideToolbar ||
          MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint);

  bool get _toolbarOpen =>
      !_showStart &&
      !_personalMix.active &&
      !_choosingRole &&
      _tab != AppTab.recorder &&
      // Other keys take the place of the toolbar then, on every page.
      !_mixer.edit.active &&
      !_mixer.choice.active &&
      (_tab != AppTab.mixer || _lastView == null || !_needsMixer(_tab));

  Widget _screen(BuildContext context) {
    final store = widget.store;
    final fullScreen =
        !_showStart &&
        (_tab == AppTab.mixer || _tab == AppTab.channel) &&
        AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => AppWindow.fullScreen(mounted && fullScreen),
    );
    // Front-door settings must not mount the mixer's FX, tools and
    // recorder shortcuts before a role is chosen.
    if (_showStart && _tab == AppTab.settings) return _pageFor(_tab, store);
    if (_showStart) {
      if (_lastView case final view?) return _lastViewScreen(view);
      return ListenableBuilder(
        listenable: store,
        builder: (context, _) => ConnectionsStartScreen(
          store: _conn,
          drafts: store,
          serverError: _serverConnectionError,
          openingServer: _serverConnecting ? _serverAddress : null,
          onCancelServer: _cancelServer,
          onConnectServer: widget.api is RemoteHost ? null : _connectServer,
          onOpenBrowser: _openServerBrowser,
          onAddDevice: _onAddDevice,
          onSettings: () => _openSettings(null),
          onHelp: () => _openSettings(SettingsSection.help),
          onOpenSceneFile: _openSceneFile,
          onPrepare: widget.api is LocalSceneFileEngine
              ? (anchor) => unawaited(_prepareShow(anchor))
              : null,
          onEnterMixer: _enterMixer,
          onWorkOffline: () {
            _offlineShow = null;
            _conn.connectSim();
            if (const bool.fromEnvironment('OPENFADER_MARKETING_FIXTURE')) {
              unawaited(stageMarketingFixture(store));
            }
            _offlineWait
              ..reset()
              ..start();
          },
        ),
      );
    }
    // Structural listener only: hot-path writes update per-strip notifiers in place
    // so a fader drag rebuilds one strip instead of the whole shell.

    return ControlNotices(
      store: store,
      mixerName: _mixer.connectionDisplayName,
      onReconnect: _personalMix.active ? null : () => _go(AppTab.connect),
      host: _givesAccess,
      covered: () => _covered,
      barTells: () =>
          store.engine.driver != 'sim' &&
          (store.losingHost || !store.engine.connected) &&
          (_personalMix.active ||
              !_choosingRole &&
                  !_atConnections &&
                  _tab != AppTab.recorder),
      child: ListenableBuilder(
        // The connection adapter forwards store changes and also releases the
        // waiting screen once the previous mix has been independently resolved.
        listenable: _conn,
        builder: (context, _) {
          if (_lastView case final view?
              when _tab == AppTab.mixer &&
                  _needsMixer(_tab) &&
                  !_hold.has(context, _placeOf(_tab))) {
            return _lastViewScreen(view);
          }
          // Choose a role once per opening, not on every return from a
          // processor or tool. A personal mix never mounts the FOH toolbar.
          if (_personalMix.active || _choosingRole) {
            _openOnlyMix();
            if (_personalMix.valid) _wasOnlyMix = _isOnlyMix;
            Timings.markFrame('role-shown');
            final away = _needsMixer(AppTab.mixer);
            return U4Shell(
              header: const SizedBox.shrink(),
              bottomSafeArea: !_personalMix.active,
              child: _personalMix.active
                  ? PersonalMixPage(
                      store: _personalMix,
                      onSettings: _openDisplaySettings,
                      onLeave: _leaveMix,
                      only: _wasOnlyMix,
                      side: _sideToolbar,
                      sideLeft: _mixer.surface.railLeft,
                      readout: _monitorReadout(side: _sideToolbar),
                      away:
                          away &&
                          (_hold.has(context, _ownMix) ||
                              !store.engine.connected ||
                              store.hostLost),
                      cover: _linkLost(),
                      tools: [
                        if (!store.accessLocked) MonitorChannelsButton(_mixer),
                      ],
                      child: _hold.over(
                        context,
                        _ownMix,
                        name: 'My mix',
                        waiting: away,
                        child: () => away
                            ? _mixAway()
                            : _onceRead(
                                MixerPage(
                                  controller: _mixer,
                                  embedded: true,
                                  personalMix: true,
                                  personalMixValid: () => _personalMix.valid,
                                  onNavigate: (_) {},
                                ),
                              ),
                      ),
                    )
                  : _assignedMix || _hostRole != null && store.engine.connected
                  ? AssignedMixEntry(
                      store: _personalMix,
                      ready:
                          _hostRole == null &&
                          !_personalMix.rightsUnknown &&
                          _personalMix.allRead,
                      onSettings: _openDisplaySettings,
                      onMonitor: _enterMix,
                      onBack: _leaveRoleChoice,
                    )
                  : MixerEntry(
                      store: _personalMix,
                      onSettings: _openDisplaySettings,
                      freshLayout:
                          store.mixerIdentified &&
                          PrefsService.instance.canStartWith(_mixer.mixerScope),
                      onEngineer: () => _startMixing(StartLayout.frontOfHouse),
                      onMonitors: () => _startMixing(StartLayout.monitors),
                      onBroadcast: () => _startMixing(StartLayout.broadcast),
                      onSkip: () {
                        // Coming back after a restart must not ask again.
                        _rememberRole('front');
                        _mixer.focusSelected();
                        setState(() => _frontOfHouseRun = _conn.connectionRun);
                        _openAsked();
                        _rememberPage();
                      },
                      onMonitor: _enterMix,
                      onBack: _leaveRoleChoice,
                    ),
            );
          }
          final narrow =
              MediaQuery.sizeOf(context).width < AppDesign.phoneBreakpoint;
          if (store.engine.strips.isNotEmpty) Timings.markFrame('mixer-shown');
          final shell = U4Shell(
            header: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (_tab == AppTab.recorder)
                  _recallBar()
                else if (!_sideToolbar)
                  _workspaceToolbar(),
              ],
            ),
            bottomSafeArea:
                !_sideToolbar &&
                _tab != AppTab.mixer &&
                !(narrow && _tab == AppTab.channel),
            child: _onceRead(
              _besideToolbar(
                _pageFor(_tab, store),
              ),
            ),
          );
          return shell;
        },
      ),
    );
  }

  bool get _isOnlyMix => _assignedMix && _personalMix.choices.length == 1;

  /// [_isOnlyMix] while the mix was last there, so that the key to leave stays
  /// the same while the mixer is away.
  bool _wasOnlyMix = false;

  /// There is nothing else to choose with one mix, so this ends the
  /// connection.
  Future<void> _leaveMix() async {
    if (_personalMix.valid && _isOnlyMix) {
      final leave = await showConsoleConfirmation(
        context,
        title: 'Leave your mix?',
        message: 'This device disconnects from the mixer.',
        confirmLabel: 'Leave mix',
      );
      if (!leave || !mounted || !_personalMix.active) return;
    }
    _rememberRole('');
    if (_personalMix.valid && _isOnlyMix ||
        _assignedMix &&
            _personalMix.halfMix &&
            _personalMix.choices.isEmpty) {
      return _leaveRoleChoice();
    }
    setState(_personalMix.leave);
  }

  /// Instead of a mix that is away and was not on the screen before.
  Widget _mixAway() {
    if (_signedOut) return _signedOutStatus();
    final reading = widget.store.engine.connected && !widget.store.hostLost;
    final stopped = _linkStopped;
    final again = _tryAgain;
    return ConsoleStatus(
      label: reading
          ? 'Reading your mix'
          : stopped
          ? 'Mixer disconnected'
          : 'Reconnecting…',
      icon: Icons.cable_outlined,
      loading: !stopped,
      action: reading || again == null
          ? null
          : ConsoleButton(label: 'Try again', onPressed: again),
    );
  }

  Widget _monitorReadout({required bool side}) => ListenableBuilder(
    listenable: _mixer,
    builder: (context, _) => Stack(
      fit: StackFit.expand,
      children: [
        Align(alignment: Alignment.centerLeft, child: _monitorLevel(side)),
        if (_personalMix.valid && widget.store.engine.mixerSilent)
          MixerSilentLane(
            wide: side,
            compact:
                side ||
                MediaQuery.sizeOf(context).width <
                    AppDesign.compactToolbarBreakpoint,
          ),
      ],
    ),
  );

  Widget _monitorLevel(bool side) => ListenableBuilder(
    listenable: _mixer,
    builder: (context, _) {
      if (!_personalMix.valid) return const SizedBox.shrink();
      final selected = _mixer.monitorSelection;
      final ch = selected?.channel;
      final mix = _personalMix.name;
      if (selected == null) {
        if (side) {
          return Center(
            child: ConsoleFitText(
              ['My mix · $mix'],
              wrap: true,
              style: AppDesign.type(
                AppDesign.controlLabel,
                color: ConsolePalette.of(context).accent,
                weight: FontWeight.w600,
              ),
            ),
          );
        }
        return ConsoleText(
          'My mix · $mix',
          role: ConsoleTextRole.sectionTitle,
          tone: ConsoleTextTone.accent,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        );
      }
      final level = _mixer.faderNoteOf(ch, selected.master);
      final ready = widget.store.controlReadyNote(ch ?? -1);
      final compact =
          side ||
          MediaQuery.sizeOf(context).width < AppDesign.compactToolbarBreakpoint;
      return ListenableBuilder(
        listenable: Listenable.merge([level, ready]),
        builder: (context, _) => SelectedControlReadout(
          stacked: side,
          compact: compact,
          data: SelectedControlReadoutData(
            // A phone has room for the name only.
            target: compact ? mix : 'My mix · $mix',
            label: selected.master ? 'Mix level' : selected.name,
            value: ready.value & 1 != 0 && level.value.isFinite
                ? '${fmtDb(level.value)} dB'
                : 'Unavailable',
          ),
        ),
      );
    },
  );

  /// The end of a recording that the recorder page has shown already.
  Object? _seenEnd;

  /// A recording or playback in the background, named in the toolbar.
  BarActivity? _activity(BuildContext context) {
    if (widget.api is! HostTransport) return null;
    final palette = ConsolePalette.of(context);
    final state = _recorder.state;
    final mode = '${state['input_mode']}';
    void open() => _go(AppTab.recorder);
    final ended = state['capture_error'];
    // The next recording can end with the same words.
    if (ended == null) _seenEnd = null;
    if (recorderTrouble(_recorder) case final trouble?) {
      return (
        label: trouble,
        icon: Icons.warning_amber_outlined,
        color: palette.amber,
        onOpen: open,
      );
    }
    if (recorderLastMinutes(state) case final minutes?) {
      return (
        label: 'Recording, $minutes min of disk left',
        icon: Icons.warning_amber_outlined,
        color: palette.amber,
        onOpen: open,
      );
    }
    if (state['transport'] == 'recording') {
      return (
        label: 'Recording',
        icon: Icons.fiber_manual_record,
        color: palette.readable(palette.meterRed),
        onOpen: open,
      );
    }
    // It ended by itself, and nobody has looked since.
    if (recordingEnded(ended) && ended != _seenEnd) {
      return (
        label: 'Recording stopped',
        icon: Icons.warning_amber_outlined,
        color: palette.amber,
        onOpen: open,
      );
    }
    if (mode.contains('recovery')) {
      return (
        label: 'Bring back live inputs',
        icon: Icons.warning_amber_outlined,
        color: palette.amber,
        onOpen: open,
      );
    }
    if (mode != 'soundcheck') return null;
    if (state['playback_error'] != null) {
      return (
        label: state['listening'] == true
            ? 'Playback stopped'
            : 'Playback stopped, inputs not live',
        icon: Icons.warning_amber_outlined,
        color: palette.amber,
        onOpen: open,
      );
    }
    return (
      label: 'Playback',
      icon: Icons.play_arrow,
      color: palette.accent,
      onOpen: open,
    );
  }

  void _channelTool(ChannelTool t) {
    switch (t) {
      case ChannelTool.scenes:
        _go(AppTab.scenes);
      case ChannelTool.fx:
        _go(AppTab.fx);
      case ChannelTool.settings:
        _go(AppTab.settings);
      case ChannelTool.routing:
        _go(AppTab.routing);
      case ChannelTool.layout:
        showMixerLayout(
          context,
          _mixer,
          _navigateMixer,
          lockAction: widget.store.lockAction,
          onLock: _toggleLock,
        );
    }
  }

  void _toggleLock() =>
      widget.store.locked && !widget.store.lockTakable
      ? widget.store.cmdUnlock()
      : widget.store.cmdLock();

  VoidCallback? Function(int) _openMeter() {
    final shown = {for (final lane in _mixer.meterLanes) lane.channel};
    return (ch) => !shown.contains(ch)
        ? null
        : () {
            _mixer.goTo(ch);
            _go(AppTab.mixer);
          };
  }

  void _navigateMixer(MixerDestination destination) =>
      _go(switch (destination) {
        MixerDestination.meters => AppTab.meters,
        MixerDestination.monitor => AppTab.monitor,
        MixerDestination.channel => AppTab.channel,
        MixerDestination.scenes => AppTab.scenes,
        MixerDestination.fx => AppTab.fx,
        MixerDestination.routing => AppTab.routing,
        MixerDestination.names => AppTab.names,
        MixerDestination.connect => AppTab.connect,
        MixerDestination.settings => AppTab.settings,
        MixerDestination.debug => AppTab.debug,
      });

  Future<void> _openPageWindow(String page) async {
    try {
      await _pageWindows?.open(page, _mixer.mixerScope);
    } catch (error) {
      debugPrint('Could not open a page window: $error');
      if (!mounted) return;
      showConsoleFeedback(
        context,
        'The window could not be opened.',
        problem: true,
      );
    }
  }

  /// A page window has the mixer only. The rest of the app opens here.
  void _showAsked(PageWindowAsk ask) {
    if (!mounted || _desktopQuitting) return;
    unawaited(widget.desktop?.show());
    final place = AppTab.values
        .where((tab) => tab.name == ask.place)
        .firstOrNull;
    // A menu or a question that is open here is answered first. Someone in a
    // mix of their own keeps the mixer as it is.
    if (place == null ||
        _personalMix.active ||
        ModalRoute.of(context)?.isCurrent == false) {
      return;
    }
    if (place == AppTab.channel) {
      final store = widget.store;
      final strip = store.engine.strips
          .where((strip) => strip.key == ask.strip)
          .firstOrNull;
      if (strip == null && ask.output == null) return;
      if (strip != null) {
        _mixer.goTo(strip.ch);
        store.openChannel(strip.ch);
      }
      if (ask.output case final output?) store.openOutputProcessing(output);
      final tab = ChannelTab.values
          .where((tab) => tab.name == ask.tab)
          .firstOrNull;
      if (tab != null) store.setTab(tab);
    }
    _go(place);
  }

  /// Where the problem of [hint] is seen and changed.
  void _openHint(LiveHint hint) {
    if (!mounted || _personalMix.active) return;
    final store = widget.store;
    final tab = switch (hint.problem) {
      LiveProblem.feedback => ChannelTab.eq,
      LiveProblem.clipping || LiveProblem.hot => ChannelTab.input,
      _ => null,
    };
    if (hint.ch case final ch?) {
      if (!store.engine.strips.any((strip) => strip.ch == ch)) return;
      _mixer.goTo(ch);
      final shown = _mixer.meterLanes.any((lane) => lane.channel == ch);
      if (tab == null && shown) return _go(AppTab.mixer);
      store.openChannel(ch);
    } else {
      if (tab == null) return _go(AppTab.mixer);
      final main = store.liveMainTarget;
      store.openOutputProcessing(main);
      if (store.outputProcessingTarget != main) return _go(AppTab.mixer);
    }
    if (tab != null) store.setTab(tab);
    _go(AppTab.channel);
  }

  VoidCallback? get _openSceneFile => widget.api is LocalSceneFileEngine
      ? () => unawaited(openSceneFileEditor(context, widget.store))
      : null;

  final _viewWait = Stopwatch();

  /// The view from before knows the names, colors and levels that the mixer
  /// has not sent yet, so it stays until they are in.
  bool get _viewWaitsForPage =>
      _lastView != null &&
      _viewWait.elapsed < ShellConnectionStore.levelsLimit &&
      !_page.read;

  /// Nor does a musician lose sight of the mix while the mixer shows whether
  /// it is still there.
  bool get _viewWaits =>
      _lastView != null &&
          (_personalMix.waiting ||
              widget.api is RemoteHost && _hostRole != null) ||
      _viewWaitsForPage;
  bool _mixWaited = false;

  bool _needsMixer(AppTab tab) {
    final engine = widget.store.engine;
    // The host has not said yet whether it has a mixer.
    if (tab == AppTab.mixer &&
        _lastView != null &&
        _hostRole != null &&
        _personalMix.rightsUnknown) {
      return true;
    }
    final place = _placeOf(tab);
    return (!engine.connected ||
            widget.store.hostLost ||
            _conn.waitingForView ||
            (tab != AppTab.mixer || _lastView == null) &&
                _hold.waits(engine, place) ||
            place == _ownMix && _hold.holds(place) && _personalMix.waiting ||
            tab == AppTab.mixer && _viewWaits) &&
        !engine.noMixer &&
        engine.linkState != 'offline' &&
        _mixerPages.contains(tab);
  }

  static const _mixerPages = {
    AppTab.mixer,
    AppTab.channel,
    AppTab.fx,
    AppTab.meters,
    AppTab.monitor,
    AppTab.routing,
    AppTab.names,
  };

  /// A phone on its side has the toolbar beside the page, at the same place on
  /// each. The recorder has keys of its own.
  bool get _sideToolbar =>
      _tab != AppTab.recorder &&
      AppDesign.landscapePhone(MediaQuery.sizeOf(context));

  /// The mixer has the toolbar in its own sidebar.
  Widget _besideToolbar(Widget page) {
    if (!_sideToolbar || _tab == AppTab.mixer && !_needsMixer(_tab)) {
      return page;
    }
    final menu =
        _tab == AppTab.channel &&
        !_needsMixer(_tab) &&
        widget.store.outputProcessingTarget == null;
    return ListenableBuilder(
      listenable: _mixer,
      builder: (context, _) {
        final held = _needsMixer(_tab)
            ? _hold.menuOf(context, _placeOf(_tab))
            : null;
        return MixerSideBar(
          left: _mixer.surface.railLeft,
          bar: (box) => Column(
            children: [
              _workspaceToolbar(
                side: true,
                below: menu || held != null
                    ? (held?.size.height ??
                              ChannelTabMenu.heightOf(
                                context,
                                widget.store,
                              )) +
                          MediaQuery.sizeOf(context).height -
                          box.maxHeight +
                          MediaQuery.paddingOf(context).bottom +
                          AppDesign.spaceSm
                    : 0,
              ),
              if (menu)
                _hold.menu(
                  ChannelTabMenu(
                    store: widget.store,
                    focus: _channelFocus,
                  ),
                )
              else if (held != null)
                SizedBox.fromSize(
                  size: held.size,
                  child: HeldPicture(held),
                ),
            ],
          ),
          child: page,
        );
      },
    );
  }

  Widget _recallBar() => PreparedBar(
    transfer: _prepared,
    onOpen: _openPrepared,
    child: SceneRecallBar(store: _scenes, showSuccess: _tab == AppTab.scenes),
  );

  /// A recall in progress lies over the readout, with its Stop. So does what
  /// is done about a lost connection.
  Widget _workspaceToolbar({bool side = false, double below = 0}) =>
      ConsoleBarCover(
        cover: _linkLost() ?? _recallBar(),
        child: ConsoleFocusArea(
          place: ConsoleAreaPlace.bar,
          child: _toolbarKeys(side: side, below: below),
        ),
      );

  Widget _toolbarKeys({required bool side, required double below}) => ListenableBuilder(
    listenable: Listenable.merge([
      _mixer,
      _fx,
      _fxReadout,
      _channelFocus,
      _recorder,
      _insertStop?.changes,
    ]),
    builder: (context, _) {
      final compact =
          MediaQuery.sizeOf(context).width < AppDesign.compactToolbarBreakpoint;
      final store = widget.store;
      Widget? readout;
      final waiting = _needsMixer(_tab);
      if (!waiting && _tab == AppTab.fx) {
        final data = _fxReadoutSession == _fx.controlSession
            ? _fxReadout.value
            : null;
        // Without a control in use the toolbar shows the name of the page.
        if (data != null) {
        readout = SelectedControlReadout(
          data: data,
          stacked: side,
          compact: compact || side,
          connectionName: _mixer.noMixer ? '' : _mixer.connectionDisplayName,
          onConnection: () => _go(AppTab.connect),
        );
        }
      } else if (!waiting &&
          _tab == AppTab.channel &&
          (store.outputProcessingTarget == null ||
              (store.outputEqSelector != null &&
                  _channelFocus.value != null))) {
        readout = ChannelToolbar(
          key: ValueKey((store.stripKey, store.bank, store.engine.driver)),
          store: store,
          compact: compact || side,
          embedded: true,
          stacked: side,
          controlFocus: _channelFocus,
          sendFocus: _sendFocus(),
          onHome: () => _go(AppTab.mixer),
          onTool: _channelTool,
          onLock: _toggleLock,
          onAllNames: _absentKeys().contains(BarItem.names)
              ? null
              : () => _go(AppTab.names),
          trailing: _mixer.noMixer
              ? null
              : ConsoleButton(
                  label: _mixer.connectionDisplayName,
                  variant: ConsoleButtonVariant.quiet,
                  size: compact
                      ? ConsoleButtonSize.dense
                      : ConsoleButtonSize.compact,
                  accent: ConsolePalette.of(context).mutedText,
                  alignment: MainAxisAlignment.end,
                  padding: ConsoleButtonPadding.none,
                  onPressed: () => _go(AppTab.connect),
                ),
        );
      }
      // Each is there only while it has something to say, with its own gap.
      final margin = EdgeInsets.only(
        left: side
            ? 0
            : compact
            ? AppDesign.spaceXs
            : AppDesign.spaceSm,
      );
      return MixerToolbar(
        controller: _mixer,
        side: side,
        below: below,
        signs: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            PendingFeedbackEqButton(store: store.feedbackEq, margin: margin),
            MidiStatusButton(_mixer, margin: margin),
            if (_monitor.offered) OscillatorStopKey(_monitor, margin: margin),
            LiveHelpButton(_liveHelp, margin: margin),
          ],
        ),
        alert: _toolbarHasStop(context) && _insertStop?.shown == true
            ? _insertStop?.stopKey()
            : null,
        compact: compact,
        actions: _barActions(context),
        onHome: () =>
            _tab == AppTab.mixer ? _openConnectionsHome() : _go(AppTab.mixer),
        homeLabel: _tab == AppTab.mixer
            ? 'Back to Connections'
            : 'Back to Mixer',
        readoutContent: readout,
      );
    },
  );

  ChannelFocus? _shownSend;
  Object? _shownSendOf;

  /// The level of the open channel in the open mix, as the strip beside its
  /// page has it. The same one until another channel or mix is open, so that a
  /// value being typed stays.
  ChannelFocus? _sendFocus() {
    final mix = _mixer.sendsOnFadersBusName;
    final ch = mix == null ? null : _mixer.selectedProcessing;
    final index = ch?.channel;
    if (mix == null || ch == null || ch.master || index == null) {
      _shownSendOf = null;
      return _shownSend = null;
    }
    final store = widget.store;
    final of = (ch.key, store.mixerFaderDestination, mix, store.connectionEpoch);
    if (of == _shownSendOf) return _shownSend;
    _shownSendOf = of;
    final level = store.mixerFaderOf(index);
    return _shownSend = ChannelFocus(
      title: 'Send to $mix',
      label: 'Level',
      fullLabel: 'Send to $mix',
      compactLabel: 'Send to $mix',
      text: () => level.value.isFinite ? '${fmtDb(level.value)} dB' : '-',
      entryText: () => fmtDb(level.value),
      valueListenable: Listenable.merge([level, store.controlReadyNote(index)]),
      editIdentity: () => (
        store.controlAccessEpoch,
        store.mixerFaderIdentity(index),
        level.value,
      ),
      min: 0,
      max: 1,
      resolveRange: () => of == _shownSendOf && level.value.isFinite
          ? store.mixerEntryRange(index)
          : null,
      apply: (db) {
        if (of == _shownSendOf) _mixer.setLevelDb(ch, db);
      },
    );
  }

  void _editLayout([BarItem? key]) {
    _go(AppTab.mixer);
    // With its panel, which leads to all that can be changed.
    key == null
        ? _mixer.edit.begin(_mixer.edit.lastTab)
        : _mixer.edit.beginAtKey(key);
  }

  /// Goes to the mixer and does [action] there.
  void _onMixer(void Function(BuildContext context) action) {
    _go(AppTab.mixer);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _tab == AppTab.mixer && !_needsMixer(AppTab.mixer)) {
        action(context);
      }
    });
  }

  /// All that is not for every show, for the list and the search of Settings.
  List<SettingsLink> _settingsLinks() {
    final absent = _absentKeys();
    final open = widget.store.engine.strips.isNotEmpty;
    return [
      if (_hasConsoleControls)
        SettingsLink(
          'Console controls',
          Icons.account_tree_outlined,
          words: 'mixer all parameters',
          row: SettingsLinkPlace.mixer,
          onOpen: () => _go(AppTab.consoleControls),
        ),
      if (_mixer.midi.supported)
        SettingsLink(
          'MIDI',
          Icons.piano_outlined,
          words: 'control surface faders usb',
          row: SettingsLinkPlace.last,
          onOpen: () => _onMixer(
            (context) => unawaited(showMidiControls(context, _mixer)),
          ),
        ),
      SettingsLink(
        'Diagnostics',
        Icons.monitor_heart_outlined,
        words: 'log network messages support',
        row: SettingsLinkPlace.help,
        onOpen: () => _go(AppTab.debug),
      ),
      if (widget.api is RemoteHost) ...[
        if (kIsWeb && widget.store.transportError.isNotEmpty)
          SettingsLink(
            'Sign in',
            Icons.login,
            row: SettingsLinkPlace.more,
            onOpen: reloadBrowserSession,
          ),
        SettingsLink(
          kIsWeb ? 'Sign out' : 'Disconnect computer',
          Icons.logout,
          row: SettingsLinkPlace.more,
          onOpen: () => unawaited(_leaveServer()),
        ),
      ],
      if (open) ...[
        SettingsLink(
          'Pages',
          Icons.layers_outlined,
          words: 'layers banks new build own',
          place: BarItem.layout.label,
          onOpen: () => _onMixer((_) => _mixer.edit.begin(EditTab.pages)),
        ),
        SettingsLink(
          'Group members',
          Icons.view_column_outlined,
          words: 'banks groups dca mute',
          place: BarItem.layout.label,
          onOpen: () => _onMixer(
            (context) => unawaited(showMixerGroupMembership(context, _mixer)),
          ),
        ),
        if (!absent.contains(BarItem.names))
          SettingsLink(
            BarItem.names.label,
            Icons.label_outline,
            words: 'rename label color icon',
            place: BarItem.layout.label,
            onOpen: () => _go(AppTab.names),
          ),
        if (!absent.contains(BarItem.channels))
          SettingsLink(
            BarItem.channels.label,
            Icons.checklist,
            words: 'select choose multiple gang',
            place: BarItem.layout.label,
            onOpen: () => _onMixer((_) => _mixer.choice.start()),
          ),
        if (!absent.contains(BarItem.mixTools))
          SettingsLink(
            BarItem.mixTools.label,
            Icons.handyman_outlined,
            words: 'copy mix presets groups pre post tap points draft gain',
            place: AppTab.mixer.label,
            onOpen: () => _onMixer(
              (context) => unawaited(showMixTools(context, _mixer)),
            ),
          ),
        if (!absent.contains(BarItem.solo) && _mixer.store.canClearSolos)
          SettingsLink(
            BarItem.solo.label,
            Icons.headset_off,
            words: 'solo off release',
            place: AppTab.mixer.label,
            onOpen: () => _onMixer(
              (context) => mixerSoloAction(context, _mixer),
            ),
          ),
        if (!absent.contains(BarItem.talkback))
          SettingsLink(
            BarItem.talkback.label,
            Icons.record_voice_over_outlined,
            words: 'talk microphone',
            place: BarItem.monitor.label,
            onOpen: () => _go(AppTab.monitor),
          ),
      ],
      if (snapshotStepShortcut(context, _scenes, _mixer.midi.release)
          case final steps?)
        SettingsLink(
          'Snapshot steps',
          Icons.view_carousel_outlined,
          words: 'next previous cue',
          place: BarItem.scenes.label,
          onOpen: steps,
        ),
    ];
  }

  Talkback? get _talkback {
    DestinationControlVm? control() => widget.store.engine.destinationControls
        .where((row) => row.talkbackGesture)
        .firstOrNull;
    final now = control();
    if (now == null) return null;
    return (
      gesture: _settings.talkbackGesture(now),
      on: () => control()?.value == 1,
      changes: _settings,
    );
  }

  /// Keys for what this mixer does not have or this device may not use. Kept
  /// while the mixer is away, so no key moves.
  Set<BarItem> _absent = const {BarItem.talkback, BarItem.monitor};

  Set<BarItem> _absentKeys() => {
    ..._mixerLacks(),
    // Nothing on this device can record, or its host does not let it.
    if (widget.api is! HostTransport || _recorderClosed) BarItem.recorder,
  };

  bool get _recorderClosed {
    final policy = widget.store.engine.clientPolicy;
    return widget.api is RemoteHost &&
        policy != null &&
        !policy.waiting &&
        !policy.allowsSharedChanges;
  }

  Set<BarItem> _mixerLacks() {
    final closed = closedKeys(_mixer, widget.store.blockedAccess);
    if (closed == null) return _absent;
    final engine = widget.store.engine;
    // The switch of the talkback is read while the mixer loads.
    final loading = engine.loadProgress?.finished == false;
    return _absent = {
      ...closed,
      if (_talkback == null &&
          (!loading || _absent.contains(BarItem.talkback)))
        BarItem.talkback,
      if (!_monitor.offered && (!loading || _absent.contains(BarItem.monitor)))
        BarItem.monitor,
    };
  }

  BarActions _barActions(BuildContext context) {
    final engine = widget.store.engine;
    final waiting = _needsMixer(_tab);
    final known = engine.connected && engine.capsReady;
    return BarActions(
      onNavigate: _navigateMixer,
      onHome: () => _go(AppTab.mixer),
      pageTitle: waiting
          ? _tab.label
          : _tab == AppTab.mixer
          ? null
          : _tab == AppTab.channel &&
                widget.store.outputProcessingTarget != null
          ? 'Output processing'
          : _tab.label,
      undo: widget.store.undoName,
      onUndo: () => undoMixChange(widget.store),
      onSnapshotSteps: _tab == AppTab.mixer && !waiting
          ? snapshotStepShortcut(context, _scenes, _mixer.midi.release)
          : null,
      onRecorder: () => _go(AppTab.recorder),
      onEditLayout: _editLayout,
      onEditKey: _needsMixer(AppTab.mixer) ? null : _editLayout,
      activity: _activity(context),
      access: _access(context),
      talkback: _talkback,
      updateReady: _updateReady,
      absent: _absentKeys(),
      unavailable: {
        if (_needsMixer(AppTab.mixer))
          for (final item in const [
            BarItem.effects,
            BarItem.meters,
            BarItem.monitor,
            BarItem.routing,
            BarItem.names,
            BarItem.channels,
            BarItem.mixTools,
          ])
            item: 'Connect a mixer first.',
        if (known && engine.fx.isEmpty && !engine.fxAsControls)
          BarItem.effects: 'The effects are not read yet.',
        if (known && _talkback == null)
          BarItem.talkback: 'The talkback is not read yet.',
        if (!known) BarItem.talkback: 'Connect a mixer to talk.',
        if (engine.strips.isEmpty)
          for (final item in const [BarItem.layout, BarItem.setups])
            item: 'Connect a mixer to change its layout.',
      },
    );
  }

  Widget _mixerPage() => MixerPage(
    controller: _mixer,
    embedded: true,
    sideToolbar: _sideToolbar ? _workspaceToolbar(side: true) : null,
    onHome: () => _openConnectionsHome(),
    onNavigate: _navigateMixer,
    bar: _barActions(context),
  );

  Widget _pageFor(AppTab t, AppStore store) =>
      _hold.over(
        context,
        t,
        name: t.label,
        waiting: _needsMixer(t),
        // The mixer has its toolbar in the picture, where the live one is now.
        alignment: _sideToolbar && _mixer.surface.railLeft
            ? Alignment.topRight
            : Alignment.topLeft,
        child: () => ConsoleFocusArea(
          key: ValueKey(t),
          place: ConsoleAreaPlace.content,
          child: _pageContent(t, store),
        ),
      );

  /// Whether the mixer had them when it was last here, so no row moves while
  /// it is away.
  bool _hasConsoleControls = false;

  Widget _pageContent(AppTab t, AppStore store) {
    if (store.engine.connected &&
        store.engine.capsReady &&
        store.engine.clientPolicy?.waiting != true) {
      _hasConsoleControls =
          store.engine.consoleControls &&
          store.engine.clientPolicy?.allowsSharedChanges != false;
    }
    if (t == AppTab.scenes && store.blockedAccess.isNotEmpty) {
      return ConsoleStatus(
        label: 'Scenes need full access',
        icon: Icons.bookmarks_outlined,
        action: ConsoleButton(
          label: 'Access limits',
          onPressed: () => _openSettings(SettingsSection.access),
        ),
      );
    }
    if (_needsMixer(t)) {
      if (_signedOut) return _signedOutStatus();
      final recovering = _conn.recovering;
      final unavailable = _conn.viewUnavailable && store.engine.connected;
      final loading =
          !unavailable &&
          (recovering ||
              store.engine.linkState.isEmpty && !store.engine.capsReady);
      return ConsoleStatus(
        label: unavailable
            ? 'Previous mix unavailable'
            : recovering
            ? 'Reconnecting…'
            : loading
            ? 'Loading mixer'
            : 'Mixer disconnected',
        icon: loading ? Icons.tune_rounded : Icons.cable_outlined,
        loading: loading,
        action: ConsoleButton(
          label: unavailable
              ? 'Open current mix'
              : loading
              ? 'Connections'
              : 'Reconnect mixer',
          onPressed: unavailable
              ? () {
                  _conn.acceptCurrentView();
                  _go(AppTab.mixer);
                }
              : () => _go(AppTab.connect),
        ),
      );
    }
    return switch (t) {
      AppTab.mixer => _mixerPage(),
      AppTab.recorder => RecorderPage(
        place: _recorderPlace,
        store: _recorder,
        nativeStore: _scenes,
        plugins: _plugins,
        insertStop: _insertStop,
        fixes: store,
        onMixer: () => _go(AppTab.mixer),
        mixerName: _mixer.noMixer ? '' : _mixer.connectionDisplayName,
        mixerTrouble: _linkTrouble,
      ),
      AppTab.meters => U4MetersPage(
        store: store,
        onClose: () => _go(AppTab.mixer),
        openChannel: _openMeter(),
      ),
      AppTab.monitor => _monitorPage,
      AppTab.names => ChannelNamesPage(
        key: ValueKey((store.engine.driver, store.connectionEpoch)),
        store: store,
        groups: () => _mixer.namedStrips,
      ),
      AppTab.channel =>
        store.outputProcessingTarget != null
            ? OutputProcessingPage(
                initialSurface: _mixer.outputSurfaceFor(store.tab,
                    output: store.outputProcessingTarget),
                tab: store.tab,
                asked: _outputsAsked,
                onTab: store.setTab,
                withRoutes: () => store.mainOutputOpen,
                stripStore: store,
                controlFocus: _channelFocus,
                store: store,
              )
            : _withShared(ValueListenableBuilder(
                valueListenable: _pluginTrack,
                builder: (context, track, _) => ChannelPage(
                  key: ValueKey((
                    store.bank,
                    store.engine.driver,
                    store.connectionEpoch,
                  )),
                  stripKey: store.stripKey,
                  store: store,
                  mixerControls: _processingMixerControls(),
                  rail: !_sideToolbar,
                  controlFocus: _channelFocus,
                  onChannelStep: _mixer.moveProcessingSelection,
                  strips: () => _mixer.namedStrips,
                  onPlugins: track == null
                      ? null
                      : () => _plugins?.openTrack(
                          context,
                          _recorder.state,
                          _recorder.takes,
                          track,
                        ),
                ),
              )),
      AppTab.scenes => U4ScenesPage(
        store: _scenes,
        onSteps: _mixer.midi.release,
        onOpenSceneFile: _openSceneFile,
        prepared: _preparedAccess(store),
      ),
      AppTab.fx => U4FxPage(
        store: _fx,
        onReadout: (readout) {
          if (!mounted || _tab != AppTab.fx) return;
          _fxReadoutSession = _fx.controlSession;
          _fxReadout.value = readout;
        },
      ),
      AppTab.routing => U4RoutingPage(store: _routing),
      AppTab.connect ||
      AppTab.settings => U4SettingsPage(
        desktop: widget.desktop,
        place: _settingsPlace,
        embedded: !_showStart,
        store: _settings,
        onClose: () {
          if (_showStart) {
            _openConnectionsHome();
          } else {
            _go(_prevTab);
          }
        },
        onEditLayout: _showStart || store.engine.strips.isEmpty
            ? null
            : _editLayout,
        // Before a mixer or a role is chosen there is nowhere to go.
        links: _showStart ? const [] : _settingsLinks(),
        connections: _showStart
            ? null
            : (page) => ConnectionsDetail(
                store: _conn,
                onOpenDebug: () => _go(AppTab.debug),
                onConnectServer: widget.api is RemoteHost
                    ? null
                    : _connectServer,
                onOpenBrowser: _openServerBrowser,
                onAddDevice: _onAddDevice,
                notice: widget.isRealEngine
                    ? null
                    : const _EngineTagBanner(isReal: false),
                page: page,
              ),
        sharing: _onAddDevice == null ? null : _joinHost,
        onAddDevice: _onAddDevice,
        serverError: widget.api is RemoteHost ? store.transportError : '',
        onOpenMixer: () {
          _showStart = false;
          _frontOfHouseRun = null;
          _conn.connectSim();
          _go(AppTab.mixer);
        },
      ),
      AppTab.debug => U4DebugPage(store: _debug),
      AppTab.consoleControls => ConsoleControlsPage(store: _consoleControls),
    };
  }

  /// The page with a bar above it while it changes several channels.
  Widget _withShared(Widget page) => Column(
    children: [
      ListenableBuilder(
        listenable: _mixer.choice,
        builder: (context, _) => _mixer.choice.settingsOpen
            ? SharedSettingsBar(
                controller: _mixer,
                onDone: () => _go(AppTab.mixer),
              )
            : const SizedBox.shrink(),
      ),
      Expanded(child: page),
    ],
  );

  Widget _processingMixerControls() => LayoutBuilder(
    builder: (context, box) {
      final wide =
          _sideToolbar ||
          MediaQuery.sizeOf(context).width >= AppDesign.phoneBreakpoint;
      return ListenableBuilder(
        listenable: _mixer,
        builder: (context, _) {
          final selected = _mixer.selectedProcessing;
          Widget strip(MixerChannel ch) {
            final store = _mixer.store;
            final pan = ch.master || ch.channel == null
                ? null
                : _mixer.panNoteOf(ch.channel!);
            final scale = pan == null ? null : store.mixerPanScale(ch.channel!);
            bool Function()? current;
            final mix = _mixer.sendsOnFadersBusName;
            final panName = mix == null ? 'Pan' : 'Pan to $mix';
            final panFocus = pan == null || scale == null
                ? null
                : ChannelFocus(
                    title: panName,
                    label: 'L/R',
                    fullLabel: panName,
                    compactLabel: panName,
                    matchesTarget: () => _mixer.sendsOnFadersBusName == mix,
                    text: () =>
                        store.controlReadyNote(ch.channel!).value & 4 != 0
                        ? panText(pan.value)
                        : '—',
                    entryText: () {
                      current = store.captureMixerEntry(ch.channel, pan: true);
                      return scale.value(pan.value).toStringAsFixed(1);
                    },
                    valueListenable: Listenable.merge([
                      pan,
                      store.controlReadyNote(ch.channel!),
                    ]),
                    min: scale.range.first,
                    max: scale.range.last,
                    resolveRange: () =>
                        store.controlReadyNote(ch.channel!).value & 4 != 0
                        ? store.mixerPanScale(ch.channel!)?.range
                        : null,
                    apply: (v) {
                      if (current?.call() == true) {
                        _mixer.setPan(ch, scale.position(v));
                      }
                    },
                  );
            final strip = MixerStrip(
              alone: true,
              channel: ch,
              controller: _mixer,
              identityChannel: ch.master ? _mixer.masterIdentityChannel : null,
              onControlFocus: (control) {
                // Null restores the toolbar's live per-strip fader readout.
                _channelFocus.value = control == MixerReadoutControl.pan
                    ? panFocus
                    : null;
              },
              compact: !wide,
              onOpenProcessing: (tab) {
                _channelFocus.value = null;
                _mixer.store.setTab(tab);
                return null;
              },
              onOpen: () {},
            );
            if (ch.master) return strip;
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                OpenMixName(_mixer),
                Expanded(child: strip),
              ],
            );
          }

          if (!wide || _sideToolbar) {
            return selected == null ? const SizedBox.shrink() : strip(selected);
          }
          final screen =
              MediaQuery.sizeOf(context).width -
              MediaQuery.paddingOf(context).horizontal;
          final railWidth = MixerGeometry.mixerRailWidth(screen);
          return Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(
                child: selected == null
                    ? const SizedBox.shrink()
                    : strip(selected),
              ),
              SizedBox(
                width: railWidth,
                child: ConsoleFocusArea(
                  place: ConsoleAreaPlace.side,
                  child: MixerRail(
                    controller: _mixer,
                    actions: _barActions(context),
                  ),
                ),
              ),
            ],
          );
        },
      );
    },
  );
}

// Backend banner: the boot-time verdict stays loud on the Link tab.

class _EngineTagBanner extends StatelessWidget {
  final bool isReal;

  const _EngineTagBanner({required this.isReal});

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: BoxDecoration(
        color: isReal
            ? ConsolePalette.of(context).successContainer
            : ConsolePalette.of(context).errorContainer,
        border: Border(
          bottom: BorderSide(
            color: isReal
                ? ConsolePalette.of(context).success
                : ConsolePalette.of(context).meterRed,
          ),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            isReal ? 'OpenFader is ready.' : 'A part of OpenFader is missing, so no mixer can be reached. Install it again.',
            style: AppDesign.text(
              color: isReal
                  ? ConsolePalette.of(context).onSuccessContainer
                  : ConsolePalette.of(context).onErrorContainer,
              size: AppDesign.smallLabel,
              weight: FontWeight.w700,
            ),
          ),
        ],
      ),
    );
  }
}
