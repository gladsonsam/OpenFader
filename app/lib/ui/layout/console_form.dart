import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_switch.dart';
import '../overlays/console_notice.dart';
import '../text/console_text.dart';
import 'console_sections.dart';

/// Settings under headings, in as many columns as have room. A name and its
/// value stay near each other, however wide the window is.
class ConsoleForm extends StatelessWidget {
  final List<ConsoleFormSection> sections;
  const ConsoleForm({super.key, required this.sections});

  static const _least = AppDesign.touchTarget * 8;
  static const _widest = AppDesign.touchTarget * 12;
  static const _gap = AppDesign.spaceXl;
  static const _most = 4;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final least = MediaQuery.textScalerOf(context).scale(_least);
      final fit = ((box.maxWidth + _gap) / (least + _gap)).floor().clamp(
        1,
        _most,
      );
      final columns = _columns(fit);
      final width = math.min(
        (box.maxWidth - _gap * (fit - 1)) / fit,
        fit == 1 ? double.infinity : _widest,
      );
      return Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: _gap,
        children: [
          for (final column in columns)
            SizedBox(
              width: width,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: AppDesign.spaceXl,
                children: column,
              ),
            ),
        ],
      );
    },
  );

  /// The sections in reading order, in columns as even as can be. A section
  /// longer than a column goes on in the next one.
  List<List<ConsoleFormSection>> _columns(int most) {
    final filled = [
      for (final section in sections)
        if (section.lines.isNotEmpty) section,
    ];
    if (most == 1) return [filled];
    final all = filled.fold(0, (sum, section) => sum + section._size);
    final share = math.max((all / most).ceil(), 8);
    final parts = [for (final section in filled) ...section._parts(share)];
    for (var limit = share; ; limit++) {
      final columns = <List<ConsoleFormSection>>[[]];
      var used = 0;
      for (final part in parts) {
        if (used > 0 && used + part._size > limit) {
          columns.add([]);
          used = 0;
        }
        columns.last.add(part);
        used += part._size;
      }
      if (columns.length <= most) return columns;
    }
  }
}

/// Lines under one heading. All lines have the same height.
class ConsoleFormSection extends StatelessWidget {
  final String title;
  final List<Widget> lines;
  const ConsoleFormSection(this.title, this.lines, {super.key});

  /// In lines, with the heading and the space under it.
  int get _size => lines.length + 2;

  List<ConsoleFormSection> _parts(int share) => _size <= share
      ? [this]
      : [
          for (var i = 0; i < lines.length; i += share - 2)
            ConsoleFormSection(
              title,
              lines.sublist(i, math.min(i + share - 2, lines.length)),
            ),
        ];

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Padding(
        padding: const EdgeInsets.fromLTRB(
          AppDesign.spaceMd,
          0,
          AppDesign.spaceMd,
          AppDesign.spaceXs,
        ),
        child: Semantics(
          header: true,
          child: ConsoleText(
            title,
            role: ConsoleTextRole.controlLabel,
            weight: FontWeight.w600,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
      ConsoleSections(children: lines),
    ],
  );
}

/// One setting: its name, and at the right end its value or its switch.
class ConsoleFormLine extends StatelessWidget {
  final String label;
  final String value;

  /// On or off. Null where there is no switch.
  final bool? on;

  /// Behind the value: what a tap leads to.
  final IconData? icon;

  /// A color before the value, for a line that sets it.
  final Color? swatch;
  final bool danger;
  final String? semanticLabel;
  final String? unavailableReason;

  /// Gets the value, for a menu beside it. Null for one that is only read.
  final ValueChanged<BuildContext>? onPressed;
  const ConsoleFormLine(
    this.label, {
    super.key,
    this.value = '',
    this.on,
    this.icon,
    this.swatch,
    this.danger = false,
    this.semanticLabel,
    this.unavailableReason,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final reason = unavailableReason;
    final press = reason == null ? onPressed : null;
    final name = semanticLabel ?? label;
    final on = this.on;
    // A menu opens at the value, not at the start of the line.
    var end = context;
    // The name gives way to the value, which takes up to half of the line.
    Widget row(double width) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: ExcludeSemantics(
              excluding: on != null,
              child: ConsoleText(
                label,
                tone: reason != null
                    ? ConsoleTextTone.subtle
                    : danger
                    ? ConsoleTextTone.danger
                    : ConsoleTextTone.normal,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ),
          if (value.isNotEmpty || icon != null)
            Builder(
              builder: (context) {
                end = context;
                return Row(
                  mainAxisSize: MainAxisSize.min,
                  spacing: AppDesign.spaceSm,
                  children: [
                    if (swatch case final color?)
                      DecoratedBox(
                        decoration: BoxDecoration(
                          color: color,
                          shape: BoxShape.circle,
                        ),
                        child: const SizedBox.square(
                          dimension: AppDesign.spaceMd,
                        ),
                      ),
                    if (value.isNotEmpty)
                      ConstrainedBox(
                        constraints: BoxConstraints(maxWidth: width / 2),
                        child: ConsoleText(
                          value,
                          tone: ConsoleTextTone.muted,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    if (icon case final icon?)
                      Icon(
                        icon,
                        size: AppDesign.removeIconSize,
                        color: p.mutedText,
                      ),
                  ],
                );
              },
            ),
          if (on != null)
            ConsoleSwitch(
              label: name,
              value: on,
              onChanged: press == null ? null : (_) => press(context),
            ),
        ],
      ),
    );
    final body = LayoutBuilder(builder: (_, box) => row(box.maxWidth));
    return SizedBox(
      height: ConsoleSectionRow.heightOf(context),
      child: Semantics(
        hint: reason,
        child: ConsoleReasonTap(
          reason: reason,
          child: on != null
              ? Material(
                  type: MaterialType.transparency,
                  child: InkWell(
                    // The switch is what gets the focus and is read out.
                    excludeFromSemantics: true,
                    canRequestFocus: false,
                    onTap: press == null ? null : () => press(end),
                    child: body,
                  ),
                )
              : onPressed == null
              ? body
              : Semantics(
                  button: true,
                  enabled: press != null,
                  label: name,
                  value: value.isEmpty ? null : value,
                  onTap: press == null ? null : () => press(end),
                  excludeSemantics: true,
                  child: Material(
                    type: MaterialType.transparency,
                    child: InkWell(
                      onTap: press == null ? null : () => press(end),
                      child: body,
                    ),
                  ),
                ),
        ),
      ),
    );
  }
}
