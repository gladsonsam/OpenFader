import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

import '../controls/console_icon_button.dart';
import '../text/console_text.dart';
import 'anchored_menu.dart';
import 'console_notice.dart';

/// Something that is needed now and then. It gets the key that opened the
/// menu, for a menu of its own.
class ConsoleMoreAction {
  final String label;

  /// A line in small letters below the name.
  final String? detail;
  final IconData icon;

  /// Drawn instead of [icon].
  final Widget? picture;

  /// Of the icon, for something that goes on.
  final Color? color;
  final ValueChanged<BuildContext> onPressed;

  /// For a switch: whether it is on now.
  final bool? on;

  /// Why it cannot be used now. Choosing it says so.
  final String? unavailableReason;

  /// Whether a line sets it apart from those above.
  final bool apart;

  /// Overrides the spoken name.
  final String? semanticLabel;
  const ConsoleMoreAction(
    this.label,
    this.icon,
    this.onPressed, {
    this.detail,
    this.picture,
    this.color,
    this.on,
    this.unavailableReason,
    this.apart = false,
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
    for (final action in actions) ...[
      if (action.apart) const PopupMenuDivider(),
      PopupMenuItem(value: action, child: _MoreLine(action, p)),
    ],
  ]);
  if (chosen == null || !anchor.mounted) return;
  if (chosen.unavailableReason case final reason?) {
    showConsoleNotice(
      anchor,
      ConsoleNotice(reason, icon: Icons.block, problem: true),
    );
  } else {
    chosen.onPressed(anchor);
  }
}

class _MoreLine extends StatelessWidget {
  final ConsoleMoreAction action;

  /// Of the place it was opened from.
  final ConsolePalette palette;
  const _MoreLine(this.action, this.palette);

  @override
  Widget build(BuildContext context) {
    final on = action.on == true;
    final reason = action.unavailableReason;
    final line = Row(
      spacing: AppDesign.spaceMd,
      children: [
        if (action.picture case final picture?)
          SizedBox.square(
            dimension: AppDesign.iconSize,
            child: OverflowBox(
              maxWidth: AppDesign.spaceXl,
              maxHeight: AppDesign.spaceXl,
              child: FittedBox(child: picture),
            ),
          )
        else
          Icon(
            action.icon,
            size: AppDesign.iconSize,
            color: action.color ?? (on ? palette.accent : palette.mutedText),
          ),
        Expanded(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(action.label, semanticsLabel: action.semanticLabel),
              if (action.detail case final detail?)
                ConsoleText(
                  detail,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
            ],
          ),
        ),
        if (on)
          Icon(Icons.check, size: AppDesign.iconSize, color: palette.accent),
      ],
    );
    return Semantics(
      toggled: action.on,
      hint: reason,
      child: reason == null ? line : ConsoleDimmed(child: line),
    );
  }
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
