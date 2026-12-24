import 'package:material_ui/material_ui.dart';

import '../../core/plugin_access.dart';
import '../../ui/console.dart';

/// How many live inserts are on, in words. None means that it is not known.
String liveInsertsOn(int count) => switch (count) {
  < 1 => 'A live insert may be on',
  1 => '1 live insert is on',
  _ => '$count live inserts are on',
};

/// For something that cannot run beside live inserts: asks, and stops them.
/// False when they stay on.
Future<bool> insertsStopped(BuildContext context, InsertStop? inserts) async {
  if (inserts == null || !inserts.live.value) return true;
  final sure = await showConsoleConfirmation(
    context,
    title: 'Stop live inserts?',
    message: 'This is only possible while they are off.',
    confirmLabel: 'Stop inserts',
    danger: true,
  );
  if (!sure || !context.mounted) return false;
  return inserts.stop(context);
}

/// Turns every live insert off. Nothing disables it.
class StopInsertsKey extends StatelessWidget {
  final String text;
  final VoidCallback onPressed;
  const StopInsertsKey({
    super.key,
    required this.text,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) => ConsoleKey(
    label: 'Stop inserts',
    semanticLabel: '$text. Stop inserts',
    icon: MediaQuery.sizeOf(context).width >= AppDesign.compactToolbarBreakpoint
        ? Icons.volume_up_outlined
        : null,
    tone: ConsoleKeyTone.danger,
    on: true,
    horizontalPadding: AppDesign.spaceSm,
    onPressed: onPressed,
  );
}

/// In the same place when they stopped by themselves: nothing sounds any more,
/// so it is a plain key that says why.
class EndedInsertsKey extends StatelessWidget {
  final VoidCallback onPressed;
  const EndedInsertsKey({super.key, required this.onPressed});

  @override
  Widget build(BuildContext context) => ConsoleKey(
    label: 'Insert ended',
    semanticLabel: 'A live insert ended. Show why',
    // With an icon it has no room beside the time on a small tablet.
    icon:
        MediaQuery.sizeOf(context).width >= AppDesign.settingsSidebarBreakpoint
        ? Icons.warning_amber_outlined
        : null,
    outlined: true,
    horizontalPadding: AppDesign.spaceSm,
    onPressed: onPressed,
  );
}

/// The same over a page that has no toolbar with room for the key.
class InsertsBar extends StatelessWidget {
  final String text;
  final Widget action;
  const InsertsBar({super.key, required this.text, required this.action});

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
    child: Row(
      spacing: AppDesign.spaceSm,
      children: [
        Expanded(
          child: ConsoleText(
            text,
            role: ConsoleTextRole.controlLabel,
            weight: FontWeight.w600,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        action,
      ],
    ),
  );
}
