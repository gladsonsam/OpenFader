import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../settings/prefs.dart';
import '../ui/console.dart';
import 'launch_screen.dart';
import 'remote_host.dart';

/// Browser entry connects only to the origin serving the real Flutter app.
class BrowserConnectionGate extends StatefulWidget {
  const BrowserConnectionGate({
    super.key,
    this.joinSecret,
    required this.connected,
  });

  /// Of the code that opened this page, or null.
  final String? joinSecret;
  final Widget Function(RemoteHost host) connected;
  @override
  State<BrowserConnectionGate> createState() => _BrowserConnectionGateState();
}

class _BrowserConnectionGateState extends State<BrowserConnectionGate> {
  final _password = TextEditingController();
  final _name = TextEditingController(text: PrefsService.instance.joinName);

  /// A code that was turned down does not work a second time.
  bool _refused = false;
  String? get _secret => _refused ? null : widget.joinSecret;
  RemoteServer? _server;
  RemoteHost? _host;
  bool _pending = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    _inspect();
  }

  static String _problem(Object error) => error is! StateError && noAnswer(error)
      ? _silent
      : plainError(error, fallback: _silent);
  static const _silent =
      'The computer does not answer. Check that OpenFader is open there, and '
      'that this device uses the same Wi-Fi.';

  Future<void> _inspect() async {
    setState(() {
      _pending = true;
      _error = null;
    });
    try {
      final server = await RemoteHost.inspect('');
      if (!mounted) return;
      _server = server;
      if (server.joined case final id?) {
        // It keeps its rights, so a code that was scanned again is not used.
        final host = await RemoteHost.resume(
          server.endpoint,
          fingerprint: server.fingerprint,
          token: id,
        );
        if (mounted) setState(() => _host = host);
      } else if (_secret != null) {
        setState(() => _pending = false);
      } else if (!server.passwordRequired) {
        await _connect();
      } else {
        setState(() => _pending = false);
      }
    } catch (error) {
      if (mounted) {
        setState(() {
          _pending = false;
          _error = _problem(error);
        });
      }
    }
  }

  Future<void> _join() async {
    final server = _server, secret = _secret, name = _name.text.trim();
    if (server == null || secret == null || name.isEmpty || _pending) return;
    setState(() {
      _pending = true;
      _error = null;
    });
    try {
      final host = await RemoteHost.join(
        [server.endpoint],
        fingerprint: server.fingerprint,
        secret: secret,
        name: name,
      );
      await PrefsService.instance.setJoinName(name).catchError((_) {});
      if (!mounted) {
        await host.disconnect();
        return;
      }
      setState(() => _host = host);
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _pending = false;
        _refused = error is StateError;
        _error = _problem(error);
      });
    }
  }

  Future<void> _connect() async {
    final server = _server;
    if (server == null) return;
    setState(() {
      _pending = true;
      _error = null;
    });
    try {
      final host = await RemoteHost.connect(server,
          password: server.passwordRequired ? _password.text : null,
          name: PrefsService.instance.joinName);
      _password.clear();
      if (!mounted) {
        await host.disconnect();
        return;
      }
      setState(() => _host = host);
    } catch (error) {
      if (mounted) {
        setState(() {
          _pending = false;
          _error = _problem(error);
        });
      }
    }
  }

  @override
  void dispose() {
    _password.dispose();
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final host = _host;
    if (host != null) return widget.connected(host);
    final palette = ConsolePalette.of(context);
    final joining = _secret != null && _server != null;
    // The page of the browser shows the same until the app draws.
    if (_pending && !joining && _server?.passwordRequired != true) {
      return const LaunchMark(label: 'Connecting to OpenFader');
    }
    return Scaffold(
        backgroundColor: palette.page,
        body: Center(
            child: SingleChildScrollView(
                child: SizedBox(
                    width: 400,
                    child: Padding(
                        padding: const EdgeInsets.all(24),
                        child: Card(
                            child: Padding(
                                padding: const EdgeInsets.all(24),
                                child: Column(
                                    mainAxisSize: MainAxisSize.min,
                                    crossAxisAlignment:
                                        CrossAxisAlignment.stretch,
                                    children: [
                                      Text('OpenFader',
                                          style: AppDesign.text(
                                              size: AppDesign.pageTitle,
                                              weight: FontWeight.w600)),
                                      const SizedBox(height: 12),
                                      if (joining)
                                        TextField(
                                          controller: _name,
                                          autofocus: true,
                                          enabled: !_pending,
                                          maxLength: 40,
                                          textCapitalization:
                                              TextCapitalization.words,
                                          textInputAction: TextInputAction.go,
                                          decoration: const InputDecoration(
                                            labelText: 'Your name',
                                            counterText: '',
                                          ),
                                          onChanged: (_) => setState(() {}),
                                          onSubmitted: (_) => _join(),
                                        )
                                      else if (_server?.passwordRequired ==
                                          true)
                                        const Text(
                                            'Enter the password of that computer.'),
                                      if (!joining &&
                                          _server?.passwordRequired ==
                                              true) ...[
                                        const SizedBox(height: 16),
                                        TextField(
                                            controller: _password,
                                            obscureText: true,
                                            autofocus: true,
                                            enabled: !_pending,
                                            autocorrect: false,
                                            enableSuggestions: false,
                                            textInputAction: TextInputAction.go,
                                            decoration: const InputDecoration(
                                                labelText: 'Password'),
                                            onSubmitted: (_) {
                                              if (!_pending) _connect();
                                            }),
                                      ],
                                      if (_error != null) ...[
                                        const SizedBox(height: 12),
                                        Text(_error!,
                                            style:
                                                TextStyle(color: palette.readable(palette.mute))),
                                      ],
                                      const SizedBox(height: 16),
                                      if (_pending)
                                        const Center(
                                            child: CircularProgressIndicator())
                                      else if (joining)
                                        ConsoleButton(
                                          variant: ConsoleButtonVariant.primary,
                                          size: ConsoleButtonSize.regular,
                                          onPressed: _name.text.trim().isEmpty
                                              ? null
                                              : _join,
                                          label: 'Join',
                                        )
                                      else
                                        ConsoleButton(
                                            variant:
                                                ConsoleButtonVariant.primary,
                                            size: ConsoleButtonSize.regular,
                                            onPressed: _server == null
                                                ? _inspect
                                                : _connect,
                                            label: _server?.passwordRequired ==
                                                        true ||
                                                    _refused
                                                ? 'Connect'
                                                : 'Try again'),
                                    ]))))))));
  }
}
