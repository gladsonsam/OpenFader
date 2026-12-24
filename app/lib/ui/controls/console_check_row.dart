import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../layout/console_sections.dart';
import '../text/console_text.dart';

/// A row of a list in a panel that is chosen with a tap, from edge to edge.
class ConsoleCheckRow extends StatelessWidget {
  final String label;

  /// Null where only a part of what the row stands for is chosen.
  final bool? checked;
  final VoidCallback? onTap;

  /// In place of the box, for a row that cannot be chosen.
  final IconData? icon;
  final Color? iconColor;

  /// Marks and values at the right end.
  final List<Widget> marks;
  final String? semanticLabel;
  const ConsoleCheckRow({
    super.key,
    required this.label,
    required this.checked,
    required this.onTap,
    this.icon,
    this.iconColor,
    this.marks = const [],
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final on = checked != false;
    return Semantics(
      container: true,
      checked: checked ?? false,
      mixed: checked == null ? true : null,
      enabled: onTap != null,
      label: semanticLabel,
      child: Material(
        color: on ? p.selected : p.rowSurface,
        child: InkWell(
          onTap: onTap,
          child: Container(
            constraints: BoxConstraints(
              minHeight: ConsoleSectionRow.heightOf(context),
            ),
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: Row(
              spacing: AppDesign.spaceSm,
              children: [
                Icon(
                  icon ??
                      switch (checked) {
                        true => Icons.check_box,
                        false => Icons.check_box_outline_blank,
                        null => Icons.indeterminate_check_box,
                      },
                  size: AppDesign.iconSize,
                  color: iconColor ?? (on ? p.accent : p.mutedText),
                ),
                Expanded(
                  child: ExcludeSemantics(
                    excluding: semanticLabel != null,
                    child: ConsoleText(
                      label,
                      role: ConsoleTextRole.controlLabel,
                      tone: onTap == null
                          ? ConsoleTextTone.muted
                          : ConsoleTextTone.normal,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      shrinks: false,
                    ),
                  ),
                ),
                ...marks,
              ],
            ),
          ),
        ),
      ),
    );
  }
}
