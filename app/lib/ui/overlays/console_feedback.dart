import 'package:material_ui/material_ui.dart';

import '../../core/plain_error.dart';
import 'console_notice.dart';

/// The result of an action as text, shown like every other notice.
VoidCallback showConsoleFeedback(BuildContext context, String message) =>
    showConsoleNotice(context, ConsoleNotice(plainMessage(message)));

/// Observes an operation result without allocating a status row.
class ConsoleFeedback extends StatefulWidget {
  const ConsoleFeedback({super.key, required this.message});
  final String? message;
  @override
  State<ConsoleFeedback> createState() => _ConsoleFeedbackState();
}

class _ConsoleFeedbackState extends State<ConsoleFeedback> {
  int _revision = 0;
  @override
  void initState() {
    super.initState();
    _show();
  }

  @override
  void didUpdateWidget(ConsoleFeedback oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.message != widget.message) _show();
  }

  void _show() {
    final revision = ++_revision;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted &&
          revision == _revision &&
          widget.message?.isNotEmpty == true) {
        showConsoleFeedback(context, widget.message!);
      }
    });
  }

  @override
  Widget build(BuildContext context) => const SizedBox.shrink();
}
