import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../overlays/console_more.dart';
import '../overlays/console_notice.dart';
import '../text/console_text.dart';
import 'console_sections.dart';

/// The first row of a page: what it is about, and the three dots at the right
/// end. It has the same height on every page and does not scroll away.
class ConsolePageRow extends StatelessWidget {
  static const height = AppDesign.controlHeight + AppDesign.spaceSm;
  final Widget child;
  final List<ConsoleMoreAction> more;
  const ConsolePageRow({super.key, required this.child, this.more = const []});

  @override
  Widget build(BuildContext context) => SizedBox(
    height: height,
    child: Row(
      spacing: AppDesign.spaceSm,
      children: [
        Expanded(child: child),
        if (more.isNotEmpty) ConsoleMoreKey(actions: more),
      ],
    ),
  );
}

/// The name of what a page shows now, where a page can show several. A tap
/// opens the others.
class ConsoleTitleChoice extends StatelessWidget {
  /// What is chosen, for a screen reader.
  final String label;
  final String value;
  final VoidCallback? onTap;
  const ConsoleTitleChoice({
    super.key,
    required this.label,
    required this.value,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    enabled: onTap != null,
    label: label,
    value: value,
    onTap: onTap,
    excludeSemantics: true,
    child: Material(
      type: MaterialType.transparency,
      child: InkWell(
        onTap: onTap,
        child: SizedBox(
          height: ConsolePageRow.height,
          child: Row(
            children: [
              Flexible(
                child: ConsoleText(
                  value,
                  role: ConsoleTextRole.dialogTitle,
                  weight: FontWeight.w500,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (onTap != null)
                Icon(
                  Icons.arrow_drop_down,
                  color: ConsolePalette.of(context).mutedText,
                ),
            ],
          ),
        ),
      ),
    ),
  );
}

/// A large row that opens something: its name, what is set now, and an arrow.
/// What it opens lies over the page, so nothing under the row moves.
class ConsoleLinkRow extends StatelessWidget {
  final String label;

  /// What is set now, in a few words.
  final String value;
  final IconData? icon;

  /// In place of [icon], as large.
  final Widget? leading;

  /// Not for a row that does something at once.
  final bool arrow;

  /// Why [onPressed] is null.
  final String? unavailableReason;

  /// Gets the row, for a menu or a panel beside it.
  final ValueChanged<BuildContext>? onPressed;

  /// A key at the right end instead of the arrow, such as a switch.
  final Widget? end;
  const ConsoleLinkRow({
    super.key,
    required this.label,
    this.value = '',
    this.icon,
    this.leading,
    this.arrow = true,
    this.unavailableReason,
    required this.onPressed,
    this.end,
  });

  static double heightOf(BuildContext context) =>
      ConsoleSectionRow.twoLinesOf(context);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final off = onPressed == null;
    final tone = off ? ConsoleTextTone.subtle : ConsoleTextTone.normal;
    final body = Row(
      spacing: AppDesign.spaceMd,
      children: [
        if (leading case final leading?)
          SizedBox.square(
            dimension: AppDesign.iconSize,
            child: IconTheme.merge(
              data: IconThemeData(
                size: AppDesign.iconSize,
                color: off ? p.disabledText : p.mutedText,
              ),
              child: leading,
            ),
          )
        else if (icon case final icon?)
          Icon(
            icon,
            size: AppDesign.iconSize,
            color: off ? p.disabledText : p.mutedText,
          ),
        Expanded(
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            spacing: AppDesign.spaceMd,
            children: [
              Flexible(
                child: ConsoleText(
                  label,
                  role: ConsoleTextRole.rowLabel,
                  weight: FontWeight.w500,
                  tone: tone,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (value.isNotEmpty)
                Flexible(
                  child: ConsoleText(
                    value,
                    role: ConsoleTextRole.controlLabel,
                    tone: off ? tone : ConsoleTextTone.muted,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
            ],
          ),
        ),
        if (end == null && arrow && !off)
          Icon(
            Icons.chevron_right,
            size: AppDesign.iconSize,
            color: p.mutedText,
          ),
      ],
    );
    final reason = off ? unavailableReason : null;
    return SizedBox(
      height: heightOf(context),
      child: Row(
        children: [
          Expanded(
            child: Builder(
              builder: (anchor) {
                final open = off ? null : () => onPressed!(anchor);
                return ConsoleReasonTap(
                  reason: reason,
                  child: Semantics(
                    button: true,
                    enabled: !off,
                    label: reason == null ? label : '$label, $reason',
                    value: value.isEmpty ? null : value,
                    onTap: open,
                    excludeSemantics: true,
                    child: Material(
                      type: MaterialType.transparency,
                      child: InkWell(
                        onTap: open,
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: AppDesign.spaceMd,
                          ),
                          child: body,
                        ),
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          if (end case final end?)
            Padding(
              padding: const EdgeInsets.only(right: AppDesign.spaceMd),
              child: end,
            ),
        ],
      ),
    );
  }
}
