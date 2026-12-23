import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import 'console_key.dart';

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
    return PopupMenuButton<T>(
      tooltip: label,
      initialValue: value,
      enabled: onChanged != null,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      position: PopupMenuPosition.under,
      color: palette.chip,
      constraints: AppDesign.selectMenuConstraints,
      onSelected: onChanged,
      itemBuilder: (_) => [
        for (final option in options)
          CheckedPopupMenuItem<T>(
              height: AppDesign.controlHeight,
              value: option.$1,
              checked: option.$1 == value,
              child: Text(option.$2,
                  style: AppDesign.type(AppDesign.controlLabel))),
      ],
      child: Semantics(
        button: true,
        enabled: onChanged != null,
        child: CustomPaint(
          painter: RubberKeyPainter(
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
                child: Text(selectedLabel,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: AppDesign.type(AppDesign.controlLabel,
                        color: section && onChanged == null
                            ? palette.disabledText
                            : palette.text))),
            const SizedBox(width: AppDesign.spaceMd),
            Icon(Icons.expand_more,
                size: AppDesign.sectionTitle, color: palette.mutedText),
          ]),
        )),
      ),
    );
  }
}
