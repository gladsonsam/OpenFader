import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_switch.dart';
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

  /// Why [onTap] is null, where there is a choice at other times. A tap says
  /// it.
  final String? unavailableReason;
  const ConsoleTitleChoice({
    super.key,
    required this.label,
    required this.value,
    required this.onTap,
    this.unavailableReason,
  });

  @override
  Widget build(BuildContext context) => ConsoleReason(
    reason: onTap == null ? unavailableReason : null,
    builder: (context, say) => Semantics(
      button: true,
      enabled: onTap != null,
      label: label,
      value: value,
      hint: say == null ? null : unavailableReason,
      onTap: onTap ?? say,
      excludeSemantics: true,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          onTap: onTap ?? say,
          canRequestFocus: onTap != null,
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
                // Stays while the choice is held, so that nothing moves.
                if (onTap != null || say != null)
                  Icon(
                    Icons.arrow_drop_down,
                    color: ConsolePalette.of(context).mutedText,
                  ),
              ],
            ),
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

  /// Why [onPressed] is null.
  final String? unavailableReason;

  /// Gets the row, for a menu or a panel beside it.
  final ValueChanged<BuildContext>? onPressed;

  /// A key at the right end instead of the arrow, such as a switch.
  final Widget? end;

  /// Another mark, or none, for a row that does something at once.
  final IconData? arrow;

  /// In a list beside the open page: whether this is the one.
  final bool? selected;

  /// It deletes something.
  final bool danger;

  /// What a screen reader calls it, where [label] needs its surroundings.
  final String? semanticLabel;
  const ConsoleLinkRow({
    super.key,
    required this.label,
    this.value = '',
    this.icon,
    this.leading,
    this.unavailableReason,
    required this.onPressed,
    this.end,
    this.arrow = Icons.chevron_right,
    this.selected,
    this.danger = false,
    this.semanticLabel,
  });

  static double heightOf(BuildContext context) =>
      ConsoleSectionRow.twoLinesOf(context);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final off = onPressed == null;
    final tone = off
        ? ConsoleTextTone.subtle
        : danger
        ? ConsoleTextTone.danger
        : selected == false
        ? ConsoleTextTone.muted
        : ConsoleTextTone.normal;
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
        // Beside the open page it leads nowhere else.
        if (arrow case final arrow? when end == null && selected == null && !off)
          Icon(
            arrow,
            size: AppDesign.iconSize,
            color: p.mutedText,
          ),
      ],
    );
    final reason = off ? unavailableReason : null;
    return SizedBox(
      height: heightOf(context),
      child: Row(
        // All of the height can be tapped.
        crossAxisAlignment: CrossAxisAlignment.stretch,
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
                    selected: selected,
                    label: reason == null
                        ? semanticLabel ?? label
                        : '${semanticLabel ?? label}, $reason',
                    value: value.isEmpty ? null : value,
                    onTap: open,
                    excludeSemantics: true,
                    child: Material(
                      type: selected == true
                          ? MaterialType.canvas
                          : MaterialType.transparency,
                      color: selected == true ? p.selected : null,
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
              child: Center(widthFactor: 1, child: end),
            ),
        ],
      ),
    );
  }
}

/// A row as large as [ConsoleLinkRow] with a switch at its end. A tap anywhere
/// on it turns the switch, which alone is read out.
class ConsoleSwitchLine extends StatelessWidget {
  final String label;
  final String? semanticLabel;
  final bool value;
  final ValueChanged<bool>? onChanged;
  const ConsoleSwitchLine({
    super.key,
    required this.label,
    this.semanticLabel,
    required this.value,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context) {
    final change = onChanged;
    return SizedBox(
      height: ConsoleLinkRow.heightOf(context),
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          excludeFromSemantics: true,
          canRequestFocus: false,
          onTap: change == null ? null : () => change(!value),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: Row(
              spacing: AppDesign.spaceMd,
              children: [
                Expanded(
                  child: ExcludeSemantics(
                    child: ConsoleText(
                      label,
                      role: ConsoleTextRole.rowLabel,
                      weight: FontWeight.w500,
                      tone: change == null
                          ? ConsoleTextTone.subtle
                          : ConsoleTextTone.normal,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
                ConsoleSwitch(
                  label: semanticLabel ?? label,
                  value: value,
                  onChanged: change,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
