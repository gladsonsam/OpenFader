import 'package:material_ui/material_ui.dart';

import '../core/join_link.dart';
import '../ui/console.dart';

/// Asks before anything is sent. [leaving] is the connection that ends with
/// it. Completes with what [onJoin] gave, or null.
Future<T?> showJoinDialog<T extends Object>(
  BuildContext context, {
  required JoinLink link,
  String? leaving,
  required Future<T> Function() onJoin,
  required void Function(T unused) onDrop,
}) => showConsoleDialog<T>(
  context,
  barrierDismissible: false,
  builder: (_) => _JoinDialog<T>(link, leaving, onJoin, onDrop),
);

class _JoinDialog<T extends Object> extends StatefulWidget {
  final JoinLink link;
  final String? leaving;
  final Future<T> Function() onJoin;
  final void Function(T unused) onDrop;
  const _JoinDialog(this.link, this.leaving, this.onJoin, this.onDrop);

  @override
  State<_JoinDialog<T>> createState() => _JoinDialogState<T>();
}

class _JoinDialogState<T extends Object> extends State<_JoinDialog<T>> {
  bool _joining = false;

  /// A code that was turned down does not work a second time.
  bool _refused = false;
  String? _error;

  Future<void> _join() async {
    setState(() => _joining = true);
    try {
      final result = await widget.onJoin();
      if (mounted) {
        Navigator.pop(context, result);
      } else {
        widget.onDrop(result);
      }
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _joining = false;
        _refused = error is StateError;
        _error = error is StateError
            ? error.message
            : 'It did not answer. Use the same network.';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final link = widget.link;
    Widget line(IconData icon, String text, {bool strong = false}) => Row(
      spacing: AppDesign.spaceMd,
      children: [
        Icon(
          icon,
          size: AppDesign.iconSize,
          color: strong ? p.accent : p.mutedText,
        ),
        Expanded(
          child: ConsoleText(
            text,
            role: strong ? ConsoleTextRole.sectionTitle : ConsoleTextRole.body,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ],
    );
    return PopScope(
      canPop: !_joining,
      child: ConsoleDialog(
        title: 'Join this computer?',
        content: SizedBox(
          width: AppDesign.dialogMaxWidth,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceMd,
            children: [
              line(
                Icons.computer,
                link.name.isEmpty ? 'No name' : link.name,
                strong: true,
              ),
              line(Icons.lan_outlined, link.hosts.join(', ')),
              if (widget.leaving case final leaving?)
                line(Icons.logout, 'You leave $leaving'),
              // Its room is kept, so nothing moves.
              SizedBox(
                height: AppDesign.controlHeight,
                child: _joining
                    ? const Center(child: LinearProgressIndicator())
                    : Semantics(
                        liveRegion: true,
                        child: ConsoleText(
                          _error ?? '',
                          role: ConsoleTextRole.body,
                          tone: ConsoleTextTone.danger,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
              ),
            ],
          ),
        ),
        actions: [
          ConsoleButton(
            label: 'Cancel',
            variant: ConsoleButtonVariant.quiet,
            size: ConsoleButtonSize.regular,
            onPressed: _joining ? null : () => Navigator.pop(context),
          ),
          ConsoleButton(
            label: 'Join',
            variant: ConsoleButtonVariant.primary,
            size: ConsoleButtonSize.regular,
            onPressed: _joining || _refused ? null : _join,
          ),
        ],
      ),
    );
  }
}
