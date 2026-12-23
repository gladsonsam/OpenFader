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
    setState(() {
      _joining = true;
      _error = null;
    });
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
    Widget line(
      IconData icon,
      String text, {
      bool strong = false,
      Color? tone,
    }) => Row(
      spacing: AppDesign.spaceMd,
      children: [
        Icon(
          icon,
          size: AppDesign.iconSize,
          color: tone ?? (strong ? p.accent : p.mutedText),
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
              if (widget.leaving case final leaving?)
                line(Icons.logout, 'You leave $leaving'),
              // One line for where it is, how it goes and what went wrong.
              Semantics(
                liveRegion: true,
                child: Stack(
                  alignment: Alignment.bottomCenter,
                  children: [
                    if (_error case final error?)
                      line(Icons.error_outline, error, tone: p.onErrorContainer)
                    else
                      line(Icons.lan_outlined, link.hosts.join(', ')),
                    if (_joining)
                      const Positioned.fill(
                        child: Center(child: LinearProgressIndicator()),
                      ),
                  ],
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
