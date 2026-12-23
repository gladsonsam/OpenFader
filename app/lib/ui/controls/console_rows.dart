import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../text/console_shrink.dart';
import '../text/console_text.dart';
import 'console_key.dart';
import 'console_switch.dart';

/// The name of a control at the left of its row in a group.
class _RowName extends StatelessWidget {
  final String label;
  const _RowName(this.label);

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
    child: ConsoleText(
      label,
      role: ConsoleTextRole.body,
      tone: ConsoleTextTone.muted,
      maxLines: 2,
      overflow: TextOverflow.ellipsis,
    ),
  );
}

/// A choice in a group: its name, and a key with the value that opens the
/// others.
class ConsoleChoiceRow extends StatelessWidget {
  final String label, value;

  /// What a screen reader calls it, where [label] needs its surroundings.
  final String? semanticLabel;
  final VoidCallback? onTap;
  const ConsoleChoiceRow({
    super.key,
    required this.label,
    required this.value,
    required this.onTap,
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      SizedBox(width: AppDesign.inlineLabelWidth, child: _RowName(label)),
      Expanded(
        child: ConsoleKey(
          expand: true,
          label: value,
          semanticLabel: '${semanticLabel ?? label}, $value',
          horizontalPadding: AppDesign.spaceSm,
          glyph: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Flexible(
                child: ConsoleShrink(
                  child: Text(
                    value,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
              const Icon(Icons.arrow_drop_down, size: AppDesign.iconSize),
            ],
          ),
          onPressed: onTap,
        ),
      ),
    ],
  );
}

/// Something that is on or off in a group: its name and its switch.
class ConsoleSwitchRow extends StatelessWidget {
  final String label;
  final String? semanticLabel;
  final bool value;
  final ValueChanged<bool>? onChanged;
  const ConsoleSwitchRow({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      Expanded(child: _RowName(label)),
      ConsoleSwitch(
        label: semanticLabel ?? label,
        value: value,
        onChanged: onChanged,
      ),
    ],
  );
}

/// A few choices side by side in a group, behind their name. All of them are
/// seen, and one tap is enough.
class ConsoleChoicesRow<T> extends StatelessWidget {
  final String label;
  final List<(T, String)> options;
  final T? selected;
  final Color? onColor;

  /// Told on a tap while nothing can be chosen.
  final String? unavailableReason;

  /// What a screen reader calls it, where [label] needs its surroundings.
  final String? semanticLabel;
  final ValueChanged<T>? onSelected;
  const ConsoleChoicesRow({
    super.key,
    required this.label,
    required this.options,
    required this.selected,
    required this.onSelected,
    this.onColor,
    this.unavailableReason,
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      SizedBox(width: AppDesign.inlineLabelWidth, child: _RowName(label)),
      for (final (value, name) in options)
        Expanded(
          child: ConsoleKey(
            expand: true,
            toggle: true,
            on: value == selected,
            onColor: onColor,
            label: name,
            semanticLabel: '${semanticLabel ?? label}, $name',
            unavailableReason: unavailableReason,
            tone: ConsoleKeyTone.accent,
            horizontalPadding: AppDesign.spaceXs,
            onPressed: switch (onSelected) {
              final change? => () {
                if (value != selected) change(value);
              },
              null => null,
            },
          ),
        ),
    ],
  );
}

/// What the mixer only tells: its name and the value.
class ConsoleReadoutRow extends StatelessWidget {
  final String label, value;
  const ConsoleReadoutRow({
    super.key,
    required this.label,
    required this.value,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    label: '$label, $value',
    excludeSemantics: true,
    child: ConstrainedBox(
      constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(child: _RowName(label)),
          Flexible(
            child: ConsoleText(
              value,
              role: ConsoleTextRole.controlLabel,
              weight: FontWeight.w600,
              textAlign: TextAlign.end,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    ),
  );
}
