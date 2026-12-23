import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';

/// How many live inserts are on, in words. None means that it is not known.
String liveInsertsOn(int count) => switch (count) {
  < 1 => 'A live insert may be on',
  1 => '1 live insert is on',
  _ => '$count live inserts are on',
};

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
  Widget build(BuildContext context) => Tooltip(
    message: text,
    excludeFromSemantics: true,
    child: ConsoleKey(
      label: 'Stop inserts',
      semanticLabel: '$text. Turn all off',
      icon:
          MediaQuery.sizeOf(context).width >= AppDesign.compactToolbarBreakpoint
          ? Icons.volume_up_outlined
          : null,
      tone: ConsoleKeyTone.danger,
      on: true,
      horizontalPadding: AppDesign.spaceSm,
      onPressed: onPressed,
    ),
  );
}

/// The same over a page that has no toolbar with room for the key.
class StopInsertsBar extends StatelessWidget {
  final String text;
  final VoidCallback onPressed;
  const StopInsertsBar({
    super.key,
    required this.text,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: AppDesign.spaceMd),
    child: ConsoleSections(
      children: [
        Padding(
          padding: AppDesign.controlPadding,
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Icon(
                Icons.volume_up_outlined,
                size: AppDesign.iconSize,
                color: consoleTextColor(context, ConsoleTextTone.warning),
              ),
              Expanded(
                child: ConsoleText(
                  text,
                  role: ConsoleTextRole.controlLabel,
                  weight: FontWeight.w600,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              ConsoleKey(
                label: 'Stop inserts',
                semanticLabel: '$text. Turn all off',
                tone: ConsoleKeyTone.danger,
                on: true,
                onPressed: onPressed,
              ),
            ],
          ),
        ),
      ],
    ),
  );
}
