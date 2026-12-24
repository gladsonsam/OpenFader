import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_icon_button.dart';
import 'anchored_menu.dart';

/// Something that is needed now and then. It gets the key that opened the
/// menu, for a menu of its own.
class ConsoleMoreAction {
  final String label;
  final IconData icon;
  final ValueChanged<BuildContext> onPressed;

  /// For a switch: whether it is on now.
  final bool? on;

  /// Overrides the spoken name.
  final String? semanticLabel;
  const ConsoleMoreAction(
    this.label,
    this.icon,
    this.onPressed, {
    this.on,
    this.semanticLabel,
  });
}

/// The menu of a [ConsoleMoreKey], for a key that also shows something else.
Future<void> showConsoleMore(
  BuildContext anchor,
  List<ConsoleMoreAction> actions,
) async {
  final p = ConsolePalette.of(anchor);
  final chosen = await showAnchoredMenu<ConsoleMoreAction>(anchor, [
    for (final action in actions)
      PopupMenuItem(
        value: action,
        child: Semantics(
          toggled: action.on,
          child: Row(
            spacing: AppDesign.spaceMd,
            children: [
              Icon(
                action.icon,
                size: AppDesign.iconSize,
                color: action.on == true ? p.accent : p.mutedText,
              ),
              Expanded(
                child: Text(action.label, semanticsLabel: action.semanticLabel),
              ),
              if (action.on == true)
                Icon(Icons.check, size: AppDesign.iconSize, color: p.accent),
            ],
          ),
        ),
      ),
  ]);
  if (anchor.mounted) chosen?.onPressed(anchor);
}

/// The three dots. Everything that is not the reason to be on a page is in
/// their menu. They stand at the right end of the first row of the page.
class ConsoleMoreKey extends StatelessWidget {
  final List<ConsoleMoreAction> actions;

  /// The spoken name, where a page has more than one.
  final String label;
  const ConsoleMoreKey({super.key, required this.actions, this.label = 'More'});

  @override
  Widget build(BuildContext context) => actions.isEmpty
      ? const SizedBox.shrink()
      : Builder(
          builder: (anchor) => ConsoleIconButton(
            label: label,
            onPressed: () => showConsoleMore(anchor, actions),
            child: Icon(
              Icons.more_vert,
              size: AppDesign.spaceXl + AppDesign.spaceXs,
              color: ConsolePalette.of(context).mutedText,
            ),
          ),
        );
}
