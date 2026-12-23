import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../text/console_shrink.dart';
import '../../palette.dart';
import '../layout/console_edges.dart';
import '../layout/console_sections.dart';
import '../text/console_text.dart';
import 'console_key.dart';

/// The arrow of everything that opens a list of choices, in the ink of the key
/// it stands in.
class ConsoleSelectArrow extends StatelessWidget {
  final Color? color;
  const ConsoleSelectArrow({super.key, this.color});

  @override
  Widget build(BuildContext context) =>
      ConsoleEndIcon(Icons.arrow_drop_down, color: color);
}

/// The face of a key that opens choices: the one in use at the left and the
/// arrow at the right end. Goes in [ConsoleKey.glyph] of a key as wide as its
/// place.
class ConsoleSelectFace extends StatelessWidget {
  final String text;

  /// Before the text, such as a small picture of the choice.
  final Widget? leading;

  /// Before the arrow.
  final Widget? mark;
  const ConsoleSelectFace(this.text, {super.key, this.leading, this.mark});

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      ?leading,
      Expanded(
        child: Align(
          alignment: Alignment.centerLeft,
          child: ConsoleShrink(
            child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
        ),
      ),
      ?mark,
      const ConsoleSelectArrow(),
    ],
  );
}

class ConsoleSelect<T> extends StatelessWidget {
  final String label;
  /// Display pending or unavailable status without changing native options.
  final String? displayLabel;
  final T value;
  final List<(T, String)> options;
  final ValueChanged<T>? onChanged;
  final double maxWidth;
  /// Fill the bounded width allocated by a form or row.
  final bool expand;
  /// Part of a [ConsoleSectionRow]: fills its place, without a body of its own.
  final bool section;
  const ConsoleSelect(
      {super.key,
      this.section = false,
      required this.label,
      this.displayLabel,
      required this.value,
      required this.options,
      required this.onChanged,
      this.expand = false,
      this.maxWidth = AppDesign.selectMaxWidth});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final selectedLabel =
        displayLabel ??
        options.where((o) => o.$1 == value).firstOrNull?.$2 ?? '$value';
    final change = onChanged;
    // A menu takes null for closed without a choice. In a record, null is a
    // choice like any other.
    final menu = PopupMenuButton<(T,)>(
      tooltip: label,
      initialValue: (value,),
      enabled: onChanged != null,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      position: PopupMenuPosition.under,
      color: palette.chip,
      constraints: AppDesign.selectMenuConstraints,
      onSelected: change == null ? null : (choice) => change(choice.$1),
      itemBuilder: (_) => [
        for (final option in options)
          CheckedPopupMenuItem<(T,)>(
              height: AppDesign.controlHeight,
              value: (option.$1,),
              checked: option.$1 == value,
              child: Text(option.$2,
                  style: AppDesign.type(AppDesign.controlLabel))),
      ],
      child: Semantics(
        button: true,
        enabled: onChanged != null,
        label: label,
        value: selectedLabel,
        excludeSemantics: true,
        child: CustomPaint(
          painter: RubberKeyPainter(
              radius: section ? BorderRadius.zero : AppDesign.actionCorners,
              skin: section
                  ? RubberKeySkin(
                      fill: onChanged == null
                          ? palette.rowSurface
                          : palette.sectionKey,
                      text: palette.text)
                  : onChanged == null
                  ? RubberKeySkin.off(palette).disabled(palette)
                  : RubberKeySkin.off(palette)),
          child: Container(
          constraints: BoxConstraints(
              minHeight: AppDesign.touchTarget, maxWidth: maxWidth),
          padding: AppDesign.controlPadding,
          child: Row(mainAxisSize: expand ? MainAxisSize.max : MainAxisSize.min, children: [
            Flexible(
                fit: expand ? FlexFit.tight : FlexFit.loose,
                child: ConsoleShrink(child: Text(selectedLabel,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: AppDesign.type(AppDesign.controlLabel,
                        weight: section ? FontWeight.w400 : FontWeight.w600,
                        color: onChanged == null
                            ? palette.disabledText
                            : palette.text)))),
            const SizedBox(width: AppDesign.spaceSm),
            ConsoleSelectArrow(
                color: onChanged == null ? palette.disabledText : palette.text),
          ]),
        )),
      ),
    );
    // The name is told already.
    return TooltipTheme(
      data: TooltipTheme.of(context).copyWith(excludeFromSemantics: true),
      child: menu,
    );
  }
}

/// A [ConsoleSelect] behind its name, as one row of [ConsoleSections] or of a
/// group.
class ConsoleSelectRow<T> extends StatelessWidget {
  final String label;
  final double labelWidth;
  final T value;
  final List<(T, String)> options;
  final ValueChanged<T>? onChanged;

  /// A key behind it.
  final Widget? end;

  /// False in a group: the select has a body of its own.
  final bool section;
  const ConsoleSelectRow({
    super.key,
    required this.label,
    this.labelWidth = AppDesign.touchTarget * 2,
    required this.value,
    required this.options,
    required this.onChanged,
    this.end,
    this.section = true,
  });

  @override
  Widget build(BuildContext context) => section
      ? _row()
      : Row(
          spacing: AppDesign.spaceSm,
          children: [
            SizedBox(
              width: AppDesign.inlineLabelWidth,
              child: ExcludeSemantics(
                child: ConsoleText(
                  label,
                  tone: ConsoleTextTone.muted,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
            Expanded(child: _select()),
            ?end,
          ],
        );

  Widget _select() => ConsoleSelect<T>(
    section: section,
    label: label,
    expand: true,
    maxWidth: double.infinity,
    value: value,
    options: options,
    onChanged: onChanged,
  );

  Widget _row() => ConsoleSectionRow(
    children: [
      Container(
        width: labelWidth,
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        alignment: Alignment.centerLeft,
        child: ExcludeSemantics(
          child: ConsoleText(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
      Expanded(child: _select()),
      ?end,
    ],
  );
}
