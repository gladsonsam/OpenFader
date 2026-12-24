// BootGate drives staged boot behind the launch screen, then swaps in
// the full-port shell. Desk discovery lives in the Link tab.
import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'boot/boot_controller.dart';
import 'boot/browser_connection_gate.dart';
import 'boot/browser_place.dart';
import 'boot/browser_session.dart';
import 'engine_protocol.dart';
import 'boot/launch_screen.dart';
import 'boot/host_transport.dart';
import 'core/error_log.dart';
import 'core/join_link.dart';
import 'core/timings.dart';
import 'desktop/desktop_integration.dart';
import 'desktop/page_windows.dart';
import 'settings/prefs.dart';
import 'settings/recents.dart';
import 'settings/settings_file.dart';
import 'shell/app_router.dart';
import 'shell/connection_store.dart';
import 'shell/last_view.dart';
import 'shell/last_view_screen.dart';
import 'shell/stop_over_dialogs.dart';
import 'mixer/components/bar_status.dart';
import 'shell/page_window_shell.dart';
import 'theme.dart';
import 'ui/console.dart';

Future<void> main(List<String> arguments) async {
  Timings.mark('main');
  WidgetsFlutterBinding.ensureInitialized();
  ErrorLog.watch();
  Timings.watchFrames();
  // The app has menus of its own for the secondary button.
  if (kIsWeb) unawaited(BrowserContextMenu.disableContextMenu());
  if (PageWindowLink.asked(arguments)) {
    final link = await PageWindowLink.join(arguments);
    await _readSettings();
    return runApp(OpenfaderApp(home: PageWindowGate(link: link)));
  }
  // Before anything reads a setting.
  SettingsFile.use();
  if (!kIsWeb) {
    WidgetsBinding.instance.addObserver(_joinLinks);
    _joinLinks.take(
      WidgetsBinding.instance.platformDispatcher.defaultRouteName,
    );
  }
  // Before the app writes its own page into the address.
  final joinSecret = kIsWeb ? takeBrowserJoinSecret() : null;
  if (joinSecret == null) BrowserPlace.instance?.start();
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
        final theme = u4Theme(
          brightness: brightness,
          accent: PrefsService.instance.accent,
          contrast:
              PrefsService.instance.highContrast ||
              // Asked for by the device.
              MediaQuery.highContrastOf(context),
          largeTargets: PrefsService.instance.largeTargets,
        ).copyWith(visualDensity: density);
        return MaterialApp(
          navigatorKey: desktop?.navigatorKey,
          title: 'OpenFader',
          debugShowCheckedModeBanner: false,
          theme: theme,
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
              child: StopStrip(child: CallbackShortcuts(
                bindings: {
                  if (desktop != null)
                    const SingleActivator(
                      LogicalKeyboardKey.keyQ,
                      control: true,
                    ): () =>
                        desktop!.requestQuit(),
                },
                child: ConsoleFocusRing(child: Listener(
                  onPointerDown: desktop?.pointerDown,
                  onPointerUp: desktop?.pointerEnded,
                  onPointerCancel: desktop?.pointerEnded,
                  child: child!,
                )),
              )),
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
  late final _status = BarStatusSource(
    widget.lastView == null
        ? null
        : BarStatus(
            name: RecentMixers.nameOf(PrefsService.instance.lastMixerAddr),
          ),
  );

  /// The page from memory stays as it is for a mixer that answers in this
  /// time. On a slow device the shell takes time from the connection.
  static const _calm = Duration(milliseconds: 1500);

  /// The app did not start. The launch screen says why, also over a saved view.
  late bool _failed = _boot.error != null;

  /// One widget for as long as it is shown, so that it is built once.
  late final _view = widget.lastView == null
      ? null
      : LastViewScreen(view: widget.lastView!, status: _status);

  @override
  void initState() {
    super.initState();
    _boot = widget.boot ?? BootController(api: widget.api);
    widget.desktop?.attach(this, () async {
      if (_boot.running) {
        throw StateError(
          'OpenFader is still starting. Quit again in a moment.',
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
      if (view != null && connection != null) {
        // What is in sight is read before the rest.
        store.showStrips(view.store.stripsOnScreen);
        void follow() => _status.advance(connection.opening.value);
        follow();
        connection.opening.addListener(follow);
        await connection.opened(_calm);
        if (mounted) connection.opening.removeListener(follow);
      }
      if (!mounted) {
        connection?.dispose();
        return views.dispose();
      }
      widget.desktop?.detach(this);
      setState(() {
        _shell = AppShell(
          desktop: widget.desktop,
          api: api,
          store: store,
          initialTab: AppTab.mixer,
          isRealEngine: _boot.isRealEngine,
          connection: connection,
          views: views,
          // The shell knows when all of the page has been read.
          lastView: view,
          viewStatus: view == null ? null : _status,
        );
      });
    }
  }

  @override
  void dispose() {
    if (_shell == null) widget.desktop?.detach(this);
    _status.dispose();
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
            valueListenable: _status.at,
            builder: (context, status, view) =>
                status == null ? const SizedBox.shrink() : view!,
            child: _view,
          ),
        // While the app starts it could not quit yet.
        if (widget.desktop != null && _shell == null && _failed)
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
