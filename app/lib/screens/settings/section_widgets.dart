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

/// The rows of a page. Search can show each of them and each key.
class _Form extends StatelessWidget {
  final List<ConsoleFormRow> rows;
  const _Form(this.rows);

  @override
  Widget build(BuildContext context) => ConsoleForm(
    rows: rows,
    frame: (row, child) => _Findable(label: row.label, child: child),
  );
}

/// A key that opens or does something.
class _Key extends StatelessWidget {
  /// For search and screen readers, which do not know the row.
  final String name;

  /// On the key, where the row already says the rest.
  final String? label;
  final String? value;
  final bool? on;
  final bool choice, danger;
  final Color? swatch;
  final IconData? trailing;

  /// Why it cannot be used now. A tap tells it.
  final String? unavailableReason;
  final FutureOr<void> Function(BuildContext key) onTap;
  const _Key(
    this.name, {
    this.label,
    this.value,
    this.on,
    this.choice = false,
    this.danger = false,
    this.swatch,
    this.trailing,
    this.unavailableReason,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) => _Findable(
    label: name,
    child: ConsoleFormKey(
      label ?? name,
      semanticLabel: name,
      value: value,
      on: on,
      choice: choice,
      danger: danger,
      swatch: swatch,
      trailing: trailing,
      unavailableReason: unavailableReason,
      onPressed: (key) => _runSettingsAction(context, () => onTap(key)),
    ),
  );
}

/// A key that is lit while its setting is on.
_Key _toggle(
  String name,
  String label,
  bool value,
  Future<void> Function(bool) onChanged,
) => _Key(
  name,
  label: label,
  on: value,
  onTap: (_) => onChanged(!value),
);

/// One key for each of a few [options]. The one in use has an outline.
List<Widget> _choices<T>(
  String name,
  T value,
  List<(T, String)> options,
  Future<void> Function(T) onChanged,
) => [
  for (final (option, label) in options)
    _Key(
      '$name, $label',
      label: label,
      on: option == value,
      choice: true,
      onTap: (_) async {
        if (option != value) await onChanged(option);
      },
    ),
];

/// Something to read among the keys.
class _Value extends StatelessWidget {
  final String text;
  const _Value(this.text);

  @override
  Widget build(BuildContext context) => SizedBox(
    height: ConsoleSectionRow.heightOf(context),
    child: Align(
      alignment: Alignment.centerLeft,
      child: ConsoleText(
        text,
        weight: FontWeight.w600,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
    ),
  );
}
