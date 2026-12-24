import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_key.dart';
import '../text/console_text.dart';
import 'console_sections.dart';

/// Settings as rows: a name at the left and its keys beside it. All keys of a
/// form have the same width and stand in the same columns.
class ConsoleForm extends StatelessWidget {
  final List<ConsoleFormRow> rows;

  /// Around each row, over its full width.
  final Widget Function(ConsoleFormRow row, Widget child)? frame;
  const ConsoleForm({super.key, required this.rows, this.frame});

  static const _gap = AppDesign.spaceSm;
  static const _least = AppDesign.touchTarget * 3;
  static const _widest = AppDesign.touchTarget * 4.5;
  static const _name = AppDesign.touchTarget * 3.5;

  /// Below this the name stands over its keys.
  static const _beside = AppDesign.narrowBreakpoint;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final scale = MediaQuery.textScalerOf(context).scale;
      final beside = box.maxWidth >= scale(_beside);
      final name = beside ? scale(_name) : 0.0;
      final room = box.maxWidth - AppDesign.spaceMd * 2 - name;
      final columns = ((room + _gap) / (scale(_least) + _gap)).floor().clamp(
        math.min(2, (room / AppDesign.touchTarget).floor()),
        8,
      );
      final width = math.min(
        (room - _gap * (columns - 1)) / columns,
        scale(_widest),
      );
      return ConsoleSections(
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceSm),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: beside ? 0 : AppDesign.spaceXs,
              children: [
                for (final row in rows)
                  _framed(
                    row,
                    Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppDesign.spaceMd,
                        vertical: AppDesign.spaceXs,
                      ),
                      child: beside
                          ? Row(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                SizedBox(
                                  width: name,
                                  height: ConsoleSectionRow.heightOf(context),
                                  child: Align(
                                    alignment: Alignment.centerLeft,
                                    child: _label(row),
                                  ),
                                ),
                                Expanded(child: _keys(row, width)),
                              ],
                            )
                          : Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              spacing: AppDesign.spaceXs,
                              children: [_label(row), _keys(row, width)],
                            ),
                    ),
                  ),
              ],
            ),
          ),
        ],
      );
    },
  );

  Widget _framed(ConsoleFormRow row, Widget child) {
    final shown = row.dim
        ? Opacity(opacity: AppDesign.lastKnownOpacity, child: child)
        : child;
    return frame?.call(row, shown) ?? shown;
  }

  Widget _label(ConsoleFormRow row) => ConsoleText(
    row.label,
    tone: ConsoleTextTone.muted,
    weight: FontWeight.w500,
    maxLines: 1,
    overflow: TextOverflow.ellipsis,
  );

  Widget _keys(ConsoleFormRow row, double width) => Wrap(
    spacing: _gap,
    runSpacing: AppDesign.spaceXs,
    children: [
      for (final key in row.keys) SizedBox(width: width, child: key),
    ],
  );
}

/// One row of a [ConsoleForm].
class ConsoleFormRow {
  final String label;
  final List<Widget> keys;

  /// As it was last known.
  final bool dim;
  const ConsoleFormRow(this.label, this.keys, {this.dim = false});
}

/// A key of a [ConsoleForm].
class ConsoleFormKey extends StatelessWidget {
  final String label;

  /// Under [label], for a key that sets more than on and off.
  final String? value;

  /// On or off. Null for a key that opens or does something.
  final bool? on;

  /// One of a few, instead of on and off.
  final bool choice;
  final bool danger;

  /// When it is on.
  final ConsoleKeyTone tone;

  /// A color before [label], for a key that sets it.
  final Color? swatch;
  final IconData? trailing;
  final String? semanticLabel;
  final String? unavailableReason;

  /// Gets the key, for a menu beside it.
  final ValueChanged<BuildContext> onPressed;
  const ConsoleFormKey(
    this.label, {
    super.key,
    this.value,
    this.on,
    this.choice = false,
    this.danger = false,
    this.tone = ConsoleKeyTone.accent,
    this.swatch,
    this.trailing,
    this.semanticLabel,
    this.unavailableReason,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final off = unavailableReason != null;
    final value = this.value;
    final name = semanticLabel ?? label;
    return ConsoleKey(
      label: label,
      semanticLabel: value == null ? name : '$name, $value',
      width: double.infinity,
      height: ConsoleSectionRow.heightOf(context),
      horizontalPadding: AppDesign.spaceSm,
      toggle: on != null,
      on: on ?? false,
      tone: tone,
      outlined: choice,
      foreground: danger && !off ? p.readable(p.mute) : null,
      unavailableReason: unavailableReason,
      onPressed: off ? null : () => onPressed(context),
      trailing: switch (trailing) {
        final icon? => Icon(
          icon,
          size: AppDesign.removeIconSize,
          color: p.mutedText,
        ),
        null => null,
      },
      glyph: value == null
          ? _swatched(context)
          : FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  ConsoleText(
                    label,
                    role: ConsoleTextRole.caption,
                    tone: ConsoleTextTone.muted,
                    maxLines: 1,
                  ),
                  ConsoleText(
                    value,
                    weight: FontWeight.w600,
                    tone: off ? ConsoleTextTone.subtle : ConsoleTextTone.normal,
                    maxLines: 1,
                  ),
                ],
              ),
            ),
    );
  }

  Widget? _swatched(BuildContext context) {
    final color = swatch;
    if (color == null) return null;
    return Row(
      mainAxisSize: MainAxisSize.min,
      spacing: AppDesign.spaceSm,
      children: [
        DecoratedBox(
          decoration: BoxDecoration(
            color: color,
            borderRadius: AppDesign.actionCorners,
          ),
          child: const SizedBox.square(dimension: AppDesign.spaceLg),
        ),
        Flexible(
          child: Text(label, maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
      ],
    );
  }
}
