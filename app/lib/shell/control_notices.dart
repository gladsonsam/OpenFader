import 'package:material_ui/material_ui.dart';

import '../core/plain_error.dart';
import '../state/app_store.dart';
import '../ui/console.dart';

/// Says what went wrong with an edit or with the connection, over the
/// toolbar. The store has put the control back at the mixer's value by then.
class ControlNotices extends StatefulWidget {
  final AppStore store;
  final String mixerName;

  /// Opens Connections. Null where that is not open to the user.
  final VoidCallback? onReconnect;

  /// Whether the bar of the open page says itself that the host is away.
  final bool Function() barTells;
  final Widget child;
  const ControlNotices({
    super.key,
    required this.store,
    required this.mixerName,
    required this.onReconnect,
    required this.barTells,
    required this.child,
  });

  @override
  State<ControlNotices> createState() => _ControlNoticesState();
}

class _ControlNoticesState extends State<ControlNotices> {
  late int _errors;
  late bool _lost;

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
  }

  void _forget(AppStore store) {
    store.removeListener(_changed);
    store.sendNotice.removeListener(_refused);
  }

  void _refused() {
    final message = widget.store.sendNotice.value;
    if (message != null) _show(_problem(message));
  }

  void _changed() {
    final store = widget.store;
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

  void _show(ConsoleNotice notice) =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) showConsoleNotice(context, notice);
      });

  @override
  Widget build(BuildContext context) => widget.child;
}
