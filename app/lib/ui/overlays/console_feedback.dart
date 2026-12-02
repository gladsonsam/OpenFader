import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_icon_button.dart';
import '../text/console_text.dart';
import 'console_dialogs.dart';

final _feedbackEntries = Expando<VoidCallback>();

/// Transient feedback above the current route, without changing its constraints.
VoidCallback showConsoleFeedback(BuildContext context, String message) {
  final overlay = Overlay.of(context, rootOverlay: true);
  _feedbackEntries[overlay]?.call();
  final palette = ConsolePalette.of(context);
  var closed = false;
  late final OverlayEntry entry;
  void dismiss() {
    if (closed) return;
    closed = true;
    entry.remove();
    entry.dispose();
    _feedbackEntries[overlay] = null;
  }

  entry = OverlayEntry(
    builder: (toastContext) => Positioned.fill(
      child: SafeArea(
        child: Align(
          alignment: Alignment.bottomCenter,
          child: Padding(
            padding: const EdgeInsets.all(AppDesign.spaceMd),
            child: ConstrainedBox(
              constraints: const BoxConstraints(
                maxWidth: AppDesign.dialogMaxWidth,
              ),
              child: Material(
                color: palette.panel,
                shape: RoundedRectangleBorder(
                  borderRadius: AppDesign.radius,
                  side: BorderSide(color: palette.lineCtl),
                ),
                child: Padding(
                  padding: const EdgeInsets.all(AppDesign.spaceSm),
                  child: Row(
                    children: [
                      Expanded(
                        child: Semantics(
                          liveRegion: true,
                          child: ConsoleText(
                            message,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ),
                      ConsoleIconButton(
                        label: 'Message details',
                        onPressed: () {
                          showConsoleDialog<void>(
                            toastContext,
                            builder: (_) => ConsoleDialog(
                              title: 'Message',
                              message: message,
                            ),
                          );
                          dismiss();
                        },
                        child: const Icon(Icons.info_outline),
                      ),
                      ConsoleIconButton(
                        label: 'Dismiss message',
                        onPressed: dismiss,
                        child: const Icon(Icons.close),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    ),
  );
  _feedbackEntries[overlay] = dismiss;
  overlay.insert(entry);
  Future<void>.delayed(const Duration(seconds: 6), dismiss);
  return dismiss;
}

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
