part of '../settings.dart';

/// What stands on a page, under each other: a surface with rows, a line of
/// text, and seldom a second surface.
class _Column extends StatelessWidget {
  final List<Widget> children;
  const _Column(this.children);

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: AppDesign.spaceMd,
    children: children,
  );
}

/// One setting, or something to do. Search can show it.
class _Line extends StatelessWidget {
  final String name;

  /// For a screen reader, where [name] needs its surroundings.
  final String? semanticLabel;
  final String value;
  final bool? on;
  final IconData? icon;
  final Color? swatch;
  final bool danger;

  /// Why it cannot be used now. The line stays, dimmed, and tells it on a tap.
  final String? unavailableReason;

  /// Null for a line that is only read.
  final FutureOr<void> Function(BuildContext line)? onTap;
  const _Line(
    this.name, {
    this.semanticLabel,
    this.value = '',
    this.on,
    this.icon,
    this.swatch,
    this.danger = false,
    this.unavailableReason,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final tap = onTap;
    return _Findable(
      label: name,
      child: ConsoleFormLine(
        name,
        semanticLabel: semanticLabel,
        value: value,
        on: on,
        icon: icon,
        swatch: swatch,
        danger: danger,
        unavailableReason: unavailableReason,
        onPressed: tap == null
            ? null
            : (line) => _runSettingsAction(context, () => tap(line)),
      ),
    );
  }
}

_Line _switch(String name, bool value, Future<void> Function(bool) onChanged) =>
    _Line(name, on: value, onTap: (_) => onChanged(!value));

/// A few choices, which open beside the line.
_Line _choice<T>(
  String name,
  T value,
  List<(T, String)> options,
  Future<void> Function(T) onChanged, {
  String? semanticLabel,
  Color? swatch,
}) => _Line(
  name,
  semanticLabel: semanticLabel,
  swatch: swatch,
  value: [
    for (final (option, label) in options)
      if (option == value) label,
  ].join(),
  icon: Icons.arrow_drop_down,
  onTap: (line) async {
    final chosen = await showAnchoredMenu<T>(line, [
      for (final (option, label) in options)
        CheckedPopupMenuItem(
          value: option,
          checked: option == value,
          height: AppDesign.controlHeight,
          child: Text(label),
        ),
    ]);
    if (chosen != null && chosen != value) await onChanged(chosen);
  },
);
