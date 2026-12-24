import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../state/app_store.dart';
import '../ui/console.dart';

/// For a device that sees the mix and changes nothing.
ConsoleNotice viewOnlyNotice(String host) => ConsoleNotice(
  'View only. Access is given on $host.',
  icon: Icons.visibility_outlined,
);

/// Says what went wrong with an edit or with the connection, over the
/// toolbar. The store has put the control back at the mixer's value by then.
class ControlNotices extends StatefulWidget {
  final AppStore store;
  final String mixerName;

  /// Opens Connections. Null where that is not open to the user.
  final VoidCallback? onReconnect;

  /// Whether the bar of the open page says itself that the host is away.
  final bool Function() barTells;

  /// Whether the page of another computer is over this one.
  final bool Function()? covered;

  /// The computer that can give this device access. Null where this window
  /// does not tell about that.
  final String? host;
  final Widget child;
  const ControlNotices({
    super.key,
    required this.store,
    required this.mixerName,
    required this.onReconnect,
    required this.barTells,
    this.covered,
    this.host,
    required this.child,
  });

  @override
  State<ControlNotices> createState() => _ControlNoticesState();
}

class _ControlNoticesState extends State<ControlNotices> {
  late int _errors;
  late bool _lost;
  bool _viewOnly = false;

  /// The channels that this device has locked, and as which client.
  Set<int> _locks = const {};
  String _client = '';

  @override
  void initState() {
    super.initState();
    _listen();
  }

  @override
  void didUpdateWidget(ControlNotices oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.store == widget.store) return;
    _forget(oldWidget.store);
    _listen();
  }

  @override
  void dispose() {
    _forget(widget.store);
    super.dispose();
  }

  void _listen() {
    final store = widget.store;
    _errors = store.errorRevision;
    _lost = store.transportError.isNotEmpty;
    store.addListener(_changed);
    store.sendNotice.addListener(_refused);
    _viewOnly = false;
    _locks = const {};
    _tellAccess();
  }

  void _forget(AppStore store) {
    store.removeListener(_changed);
    store.sendNotice.removeListener(_refused);
  }

  void _refused() {
    final message = widget.store.sendNotice.value;
    if (message != null) _show(_problem(message));
  }

  void _tellAccess() {
    final host = widget.host, engine = widget.store.engine;
    final policy = engine.clientPolicy;
    if (host == null || policy?.waiting == true) return;
    final viewOnly = policy?.viewOnly == true;
    if (viewOnly == _viewOnly) return;
    _viewOnly = viewOnly;
    _show(
      viewOnly
          ? viewOnlyNotice(host)
          : const ConsoleNotice('Access given', icon: Icons.lock_open),
    );
  }

  void _tellLocks() {
    final engine = widget.store.engine, me = widget.store.engine.clientId;
    if (me == _client) {
      final taken = [
        for (final ch in _locks)
          if ((engine.locks[ch] ?? me) != me) ch,
      ];
      if (taken.isNotEmpty) {
        final names = [
          for (final strip in engine.strips)
            if (taken.contains(strip.ch) && strip.name.trim().isNotEmpty)
              strip.name.trim(),
        ];
        final what = names.length == taken.length && names.length <= 3
            ? names.join(', ')
            : taken.length == 1
            ? 'Your channel'
            : '${taken.length} channels';
        _show(
          ConsoleNotice(
            '$what: locked on another device.',
            icon: Icons.lock_outline,
          ),
        );
      }
    }
    _client = me;
    _locks = {
      for (final MapEntry(key: ch, value: holder) in engine.locks.entries)
        if (holder == me) ch,
    };
  }

  void _changed() {
    final store = widget.store;
    _tellAccess();
    _tellLocks();
    final lost = store.transportError.isNotEmpty;
    if (lost && !_lost && !widget.barTells()) {
      _show(
        ConsoleNotice.connectionLost(
          widget.mixerName,
          reconnect: widget.onReconnect,
        ),
      );
    }
    _lost = lost;
    if (_errors == store.errorRevision) return;
    _errors = store.errorRevision;
    final error = store.controlError;
    // The bar tells already that the mixer is away.
    final known = store.engine.linkState == 'reconnecting' && noAnswer(error);
    if (!lost && !known && error.isNotEmpty) _show(_problem(error));
  }

  ConsoleNotice _problem(String message) => noAnswer(message)
      ? const ConsoleNotice(
          'The mixer is not answering. Check your last change.',
          icon: Icons.link_off,
          problem: true,
        )
      : ConsoleNotice(
          plainError(
            message,
            fallback: 'The mixer did not accept that change.',
          ),
          icon: Icons.undo,
          problem: true,
        );

  void _show(ConsoleNotice notice) => WidgetsBinding.instance
    ..addPostFrameCallback((_) {
      if (mounted && widget.covered?.call() != true) {
        showConsoleNotice(context, notice);
      }
    })
    // Nothing else may ask for a frame on a page that stands still.
    ..ensureVisualUpdate();

  @override
  Widget build(BuildContext context) => widget.child;
}
