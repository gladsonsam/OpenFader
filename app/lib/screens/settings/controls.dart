part of '../settings.dart';

class _IconBtn extends StatelessWidget {
  final String tooltip;
  final FutureOr<void> Function() onTap;
  final Widget child;
  const _IconBtn({
    required this.tooltip,
    required this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ConsoleIconButton(
    label: tooltip,
    filled: true,
    onPressed: () => _runSettingsAction(context, onTap),
    child: child,
  );
}

class _IconBtnInline extends StatelessWidget {
  final String tooltip;
  final FutureOr<void> Function() onTap;
  final IconData icon;
  const _IconBtnInline({
    required this.tooltip,
    required this.onTap,
    this.icon = Icons.close,
  });

  @override
  Widget build(BuildContext context) => ConsoleIconButton(
    label: tooltip,
    onPressed: () => _runSettingsAction(context, onTap),
    child: Icon(
      icon,
      size: icon == Icons.close ? AppDesign.removeIconSize : AppDesign.iconSize,
      color: ConsolePalette.of(context).mutedText,
    ),
  );
}

// Awaitable wrapper so gesture and semantics taps can call async actions.
Future<void> _runSettingsAction(
  BuildContext context,
  FutureOr<void> Function() action,
) async {
  // The page can be left before it is done.
  final screen = ModalRoute.of(context)?.subtreeContext;
  try {
    await action();
  } on MixExportCancelled {
    return;
  } catch (error) {
    if (context.mounted) {
      InlineFeedbackScope.show(context, plainError(error));
    } else if (screen != null && screen.mounted) {
      showConsoleNotice(
        screen,
        ConsoleNotice(plainError(error), icon: Icons.block, problem: true),
      );
    }
  }
}
