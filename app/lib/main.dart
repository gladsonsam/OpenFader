// BootGate drives staged boot behind the launch screen, then swaps in
// the full-port shell. Desk discovery lives in the Link tab.
import 'package:material_ui/material_ui.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'boot/boot_controller.dart';
import 'boot/browser_connection_gate.dart';
import 'engine_protocol.dart';
import 'boot/launch_screen.dart';
import 'boot/host_transport.dart';
import 'core/timings.dart';
import 'desktop/desktop_integration.dart';
import 'settings/prefs.dart';
import 'settings/recents.dart';
import 'shell/app_router.dart';
import 'shell/last_view.dart';
import 'shell/last_view_screen.dart';
import 'theme.dart';
import 'ui/console.dart';

Future<void> main(List<String> arguments) async {
  Timings.mark('main');
  WidgetsFlutterBinding.ensureInitialized();
  Timings.watchFrames();
  try {
    await PrefsService.ensureInitialized();
    RecentMixers.ensureLoaded();
  } catch (error) {
    debugPrint('Preferences unavailable; using defaults: $error');
  }
  final desktop = await DesktopIntegration.initialize(
    startInTray: arguments.contains('--start-in-tray'),
  );
  Timings.mark('settings-read');
  final lastView = kIsWeb ? null : await LastView.openLast();
  Timings.markFrame('first-frame');
  runApp(OpenfaderApp(desktop: desktop, lastView: lastView));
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

class OpenfaderApp extends StatelessWidget {
  final DesktopIntegration? desktop;
  final LastView? lastView;
  const OpenfaderApp({super.key, this.desktop, this.lastView});

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: PrefsService.instance,
      builder: (context, _) {
        final density = switch (PrefsService.instance.interfaceSize) {
          'compact' => VisualDensity.compact,
          'large' => VisualDensity.comfortable,
          _ => VisualDensity.standard,
        };
        return MaterialApp(
          navigatorKey: desktop?.navigatorKey,
          title: 'OpenFader',
          debugShowCheckedModeBanner: false,
          theme: u4Theme(
            brightness: Brightness.light,
            accent: PrefsService.instance.accent,
            largeTargets: PrefsService.instance.largeTargets,
          ).copyWith(visualDensity: density),
          darkTheme: u4Theme(
            brightness: Brightness.dark,
            accent: PrefsService.instance.accent,
            largeTargets: PrefsService.instance.largeTargets,
          ).copyWith(visualDensity: density),
          themeMode: switch (PrefsService.instance.appearance) {
            'light' => ThemeMode.light,
            'system' => ThemeMode.system,
            _ => ThemeMode.dark,
          },
          themeAnimationDuration: Duration.zero,
          builder: (context, child) => AnnotatedRegion<SystemUiOverlayStyle>(
            value: Theme.of(context).brightness == Brightness.light
                ? SystemUiOverlayStyle.dark.copyWith(
                    systemNavigationBarColor: Theme.of(context)
                        .scaffoldBackgroundColor,
                  )
                : SystemUiOverlayStyle.light.copyWith(
                    systemNavigationBarColor: Theme.of(context)
                        .scaffoldBackgroundColor,
                  ),
            child: MediaQuery(
              data: MediaQuery.of(context).copyWith(
                textScaler: TextScaler.linear(PrefsService.instance.textScale),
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
          home: kIsWeb
              ? BrowserConnectionGate(connected: (host) => BootGate(api: host))
              : BootGate(desktop: desktop, lastView: lastView),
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

  /// Shown while the app starts, in place of the launch screen.
  final LastView? lastView;
  const BootGate({super.key, this.desktop, this.api, this.lastView});

  @override
  State<BootGate> createState() => _BootGateState();
}

class _BootGateState extends State<BootGate> {
  late final BootController _boot;
  bool _navigated = false;

  @override
  void initState() {
    super.initState();
    _boot = BootController(api: widget.api);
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
      if (mounted) _boot.start();
    });
  }

  void _onBoot() {
    if (_boot.done && !_navigated && mounted) {
      _navigated = true;
      final api = _boot.api;
      final store = _boot.store;
      if (api == null || store == null) {
        _navigated = false;
        return;
      }
      Navigator.of(context).pushReplacement(
        PageRouteBuilder(
          transitionDuration: Duration.zero,
          reverseTransitionDuration: Duration.zero,
          pageBuilder: (_, _, _) => AppShell(
            desktop: widget.desktop,
            api: api,
            store: store,
            initialTab: AppTab.mixer,
            isRealEngine: _boot.isRealEngine,
            lastView: widget.lastView,
          ),
        ),
      );
    }
  }

  @override
  void dispose() {
    widget.desktop?.detach(this);
    _boot.removeListener(_onBoot);
    _boot.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Stack(
      children: [
        ListenableBuilder(
          listenable: _boot,
          builder: (context, _) {
            final view = widget.lastView;
            if (view != null && _boot.error == null) {
              return LastViewScreen(
                view: view,
                step: _boot.status,
                progress: _boot.progress,
              );
            }
            return LaunchScreen(
              controller: _boot,
              onRetry: () {
                _navigated = false;
                _boot.start();
              },
            );
          },
        ),
        if (widget.desktop != null)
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
