// BootGate drives staged boot behind the launch screen, then swaps in
// the full-port shell. Desk discovery lives in the Link tab.
import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'boot/boot_controller.dart';
import 'boot/browser_connection_gate.dart';
import 'boot/browser_session.dart';
import 'engine_protocol.dart';
import 'boot/launch_screen.dart';
import 'boot/host_transport.dart';
import 'core/join_link.dart';
import 'core/timings.dart';
import 'desktop/desktop_integration.dart';
import 'desktop/page_windows.dart';
import 'settings/prefs.dart';
import 'settings/recents.dart';
import 'shell/app_router.dart';
import 'shell/connection_store.dart';
import 'shell/last_view.dart';
import 'shell/last_view_screen.dart';
import 'shell/page_window_shell.dart';
import 'theme.dart';
import 'ui/console.dart';

Future<void> main(List<String> arguments) async {
  Timings.mark('main');
  WidgetsFlutterBinding.ensureInitialized();
  Timings.watchFrames();
  if (PageWindowLink.asked(arguments)) {
    final link = await PageWindowLink.join(arguments);
    await _readSettings();
    return runApp(OpenfaderApp(home: PageWindowGate(link: link)));
  }
  if (!kIsWeb) {
    WidgetsBinding.instance.addObserver(_joinLinks);
    _joinLinks.take(
      WidgetsBinding.instance.platformDispatcher.defaultRouteName,
    );
  }
  // Before the app writes its own page into the address.
  final joinSecret = kIsWeb ? takeBrowserJoinSecret() : null;
  final settings = _readSettings();
  // The engine starts while the first page is drawn.
  final boot = kIsWeb ? null : BootController(settings: settings);
  unawaited(boot?.start());
  await settings;
  final desktop = await DesktopIntegration.initialize(
    startInTray: arguments.contains('--start-in-tray'),
  );
  Timings.mark('settings-read');
  final lastView = kIsWeb ? null : await LastView.openLast();
  Timings.markFrame('first-frame');
  runApp(
    OpenfaderApp(
      desktop: desktop,
      boot: boot,
      lastView: lastView,
      joinSecret: joinSecret,
    ),
  );
  if (desktop != null) {
    // Restore visibility after native window restoration and the first Flutter
    // frame, so a previously hidden or minimized window cannot strand startup.
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => desktop.finishLaunch(
        startInTray: arguments.contains('--start-in-tray'),
      ),
    );
  }
}

final _joinLinks = _JoinLinks();

/// Keeps a join link that opened the app until the shell can ask about it.
class _JoinLinks with WidgetsBindingObserver {
  bool take(String route) {
    if (!JoinLink.matches(route)) return false;
    openedJoinLink.value = route;
    return true;
  }

  @override
  Future<bool> didPushRouteInformation(RouteInformation route) async =>
      take('${route.uri}');
}

Future<void> _readSettings() async {
  try {
    await PrefsService.ensureInitialized();
    RecentMixers.ensureLoaded();
  } catch (error) {
    debugPrint('Preferences unavailable; using defaults: $error');
  }
}

class OpenfaderApp extends StatelessWidget {
  final DesktopIntegration? desktop;
  final BootController? boot;
  final LastView? lastView;

  /// Of the code that opened this page in a browser.
  final String? joinSecret;

  /// In place of the whole app, in a window for one page.
  final Widget? home;
  const OpenfaderApp({
    super.key,
    this.desktop,
    this.boot,
    this.lastView,
    this.joinSecret,
    this.home,
  });

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: PrefsService.instance,
      builder: (context, _) {
        final density = switch (PrefsService.instance.interfaceSize) {
          'compact' => VisualDensity.compact,
          'large' || 'larger' || 'largest' => VisualDensity.comfortable,
          _ => VisualDensity.standard,
        };
        final brightness = PrefsService.instance.appearance == 'light'
            ? Brightness.light
            : Brightness.dark;
        ThemeData theme({bool contrast = false}) =>
            u4Theme(
              brightness: brightness,
              accent: PrefsService.instance.accent,
              contrast: contrast || PrefsService.instance.highContrast,
              largeTargets: PrefsService.instance.largeTargets,
            ).copyWith(visualDensity: density);
        return MaterialApp(
          navigatorKey: desktop?.navigatorKey,
          title: 'OpenFader',
          debugShowCheckedModeBanner: false,
          theme: theme(),
          // Asked for by the device.
          highContrastTheme: theme(contrast: true),
          themeAnimationDuration: Duration.zero,
          builder: (context, child) => AnnotatedRegion<SystemUiOverlayStyle>(
            value: brightness == Brightness.light
                ? SystemUiOverlayStyle.dark.copyWith(
                    systemNavigationBarIconBrightness: Brightness.dark,
                    systemNavigationBarColor: Theme.of(context)
                        .scaffoldBackgroundColor,
                  )
                : SystemUiOverlayStyle.light.copyWith(
                    systemNavigationBarColor: Theme.of(context)
                        .scaffoldBackgroundColor,
                  ),
            child: MediaQuery(
              data: MediaQuery.of(context).copyWith(
                textScaler: TextScaler.linear(
                  PrefsService.instance.textScaleWith(
                    MediaQuery.textScalerOf(context).scale(16) / 16,
                  ),
                ),
              ),
              child: CallbackShortcuts(
                bindings: {
                  if (desktop != null)
                    const SingleActivator(
                      LogicalKeyboardKey.keyQ,
                      control: true,
                    ): () =>
                        desktop!.requestQuit(),
                },
                child: Listener(
                  onPointerDown: desktop?.pointerDown,
                  onPointerUp: desktop?.pointerEnded,
                  onPointerCancel: desktop?.pointerEnded,
                  child: TooltipVisibility(
                    visible: !DesktopIntegration.supported,
                    child: child!,
                  ),
                ),
              ),
            ),
          ),
          home:
              home ??
              (kIsWeb
                  ? BrowserConnectionGate(
                      joinSecret: joinSecret,
                      connected: (host) => BootGate(api: host),
                    )
                  : BootGate(desktop: desktop, boot: boot, lastView: lastView)),
        );
      },
    );
  }
}

/// First-frame gate: paints [LaunchScreen], then swaps in [AppShell]
/// once the store is synced.
class BootGate extends StatefulWidget {
  final DesktopIntegration? desktop;
  final EngineApi? api;

  /// Started before the first frame. Without it the gate starts its own.
  final BootController? boot;

  /// Shown while the app starts, in place of the launch screen.
  final LastView? lastView;
  const BootGate({super.key, this.desktop, this.api, this.boot, this.lastView});

  @override
  State<BootGate> createState() => _BootGateState();
}

class _BootGateState extends State<BootGate> {
  late final BootController _boot;
  bool _navigated = false;

  /// The app once it has started. It stays in this place, so that a page from
  /// memory above it is drawn once.
  Widget? _shell;
  late final _note = ValueNotifier<LastViewNote?>(
    widget.lastView == null
        ? null
        : LastViewNote.connecting(
            RecentMixers.nameOf(PrefsService.instance.lastMixerAddr),
          ),
  );
  final _opened = Stopwatch()..start();

  /// The app did not start. The launch screen says why, also over a saved view.
  late bool _failed = _boot.error != null;

  /// One widget for as long as it is shown, so that it is built once.
  late final _view = widget.lastView == null
      ? null
      : LastViewScreen(view: widget.lastView!, note: _note);

  @override
  void initState() {
    super.initState();
    _boot = widget.boot ?? BootController(api: widget.api);
    widget.desktop?.attach(this, () async {
      if (_boot.running) {
        throw StateError(
          'OpenFader is still starting. Wait for startup to finish before quitting.',
        );
      }
      final api = _boot.api;
      if (api is HostTransport) await api.quitHost();
      return true;
    });
    _boot.addListener(_onBoot);
    // Post-frame so the launch screen paints before the slow stages start.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      if (_boot.done) {
        _onBoot();
      } else if (_boot.error == null) {
        _boot.start();
      }
    });
  }

  Future<void> _onBoot() async {
    final failed = _boot.error != null;
    if (failed != _failed) setState(() => _failed = failed);
    final api = _boot.api;
    final store = _boot.store;
    if (_boot.done && !_navigated && api != null && store != null) {
      _navigated = true;
      // The mixer answers while the app builds its first page.
      final opened = _boot.takeOpened();
      final views = opened?.views ?? LastViewRecorder(store);
      final connection = opened == null
          ? await ShellConnectionStore.openLast(api, store)
          : opened.connection;
      final view = widget.lastView;
      if (view != null) {
        // The page from memory stays as it is, for a mixer that answers soon.
        await connection?.opened(LastViewNote.calm);
      }
      if (!mounted) {
        connection?.dispose();
        return views.dispose();
      }
      final arrived = connection?.arrived == true;
      widget.desktop?.detach(this);
      setState(() {
        if (arrived) _note.value = null;
        _shell = AppShell(
          desktop: widget.desktop,
          api: api,
          store: store,
          initialTab: AppTab.mixer,
          isRealEngine: _boot.isRealEngine,
          connection: connection,
          views: views,
          lastView: arrived ? null : view,
          lastViewNote: view == null || arrived ? null : _note,
        );
      });
      if (arrived) unawaited(view?.disposeLater());
    } else if (_shell == null && _opened.elapsed > LastViewNote.calm) {
      _note.value = _note.value?.at(_boot.status, _boot.progress);
    }
  }

  @override
  void dispose() {
    if (_shell == null) widget.desktop?.detach(this);
    _note.dispose();
    _boot.removeListener(_onBoot);
    _boot.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Stack(
      children: [
        if (_shell case final shell?)
          shell
        else if (_view != null && !_failed)
          const SizedBox.expand()
        else
          LaunchScreen(
            controller: _boot,
            onRetry: () {
              _navigated = false;
              _boot.start();
            },
          ),
        if (_view != null && !_failed)
          ValueListenableBuilder(
            valueListenable: _note,
            builder: (context, note, view) =>
                note == null ? const SizedBox.shrink() : view!,
            child: _view,
          ),
        // It would lie over the toolbar of a page from memory.
        if (widget.desktop != null &&
            _shell == null &&
            (_view == null || _failed))
          Positioned(
            top: 8,
            right: 8,
            child: Material(
              type: MaterialType.transparency,
              child: SafeArea(
                child: ConsoleButton(
                  label: 'Quit OpenFader',
                  variant: ConsoleButtonVariant.quiet,
                  onPressed: () => widget.desktop!.requestQuit(),
                ),
              ),
            ),
          ),
      ],
    );
  }
}
