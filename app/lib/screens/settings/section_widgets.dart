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

/// One line on the page, where a wrong choice loses something or there is
/// nothing to show.
class _Line extends StatelessWidget {
  final String text;
  const _Line(this.text);

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceLg),
    child: ConsoleText(text, tone: ConsoleTextTone.muted),
  );
}

/// A large row that opens something or does something, with what is set now.
class _Row extends StatelessWidget {
  final String label, value;
  final String? semanticLabel;
  final IconData arrow;
  final Widget? end;
  final bool danger;

  /// Why it cannot be used now. The row stays, dimmed, and tells it on a tap.
  final String? unavailableReason;
  final FutureOr<void> Function(BuildContext row) onTap;
  const _Row(
    this.label, {
    this.value = '',
    this.semanticLabel,
    this.arrow = Icons.chevron_right,
    this.end,
    this.danger = false,
    this.unavailableReason,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final reason = unavailableReason;
    return _Findable(
      label: label,
      child: Semantics(
        hint: reason,
        child: ConsoleReasonTap(
          reason: reason,
          child: ConsoleLinkRow(
            label: label,
            value: value,
            semanticLabel: semanticLabel,
            arrow: arrow,
            danger: danger,
            end: end,
            onPressed: reason != null
                ? null
                : (row) => _runSettingsAction(context, () => onTap(row)),
          ),
        ),
      ),
    );
  }
}

/// A row with a switch. A tap anywhere on it turns it.
class _SwitchRow extends StatelessWidget {
  final String label;
  final String? semanticLabel;
  final bool value;

  /// Why it cannot be turned now.
  final String? unavailableReason;
  final FutureOr<void> Function(bool) onChanged;
  const _SwitchRow(
    this.label, {
    this.semanticLabel,
    this.unavailableReason,
    required this.value,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context) {
    final reason = unavailableReason;
    void turn(bool on) => _runSettingsAction(context, () => onChanged(on));
    return _Findable(
      label: label,
      child: Semantics(
        hint: reason,
        child: ConsoleReasonTap(
          reason: reason,
          child: ConsoleSwitchLine(
            label: label,
            semanticLabel: semanticLabel,
            value: value,
            onChanged: reason == null ? turn : null,
          ),
        ),
      ),
    );
  }
}

/// A row with a few choices, which open beside it.
class _ChoiceRow extends StatelessWidget {
  final String label;
  final String? semanticLabel;
  final String value;
  final List<(String, String)> options;
  final Future<void> Function(String) onChanged;
  const _ChoiceRow(
    this.label, {
    this.semanticLabel,
    required this.value,
    required this.options,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context) => _Row(
    label,
    semanticLabel: semanticLabel,
    value: [
      for (final (option, name) in options)
        if (option == value) name,
    ].join(),
    onTap: (row) async {
      final chosen = await showAnchoredMenu<String>(row, [
        for (final (option, name) in options)
          CheckedPopupMenuItem(
            value: option,
            checked: option == value,
            height: AppDesign.controlHeight,
            child: Text(name),
          ),
      ]);
      if (chosen != null && chosen != value) await onChanged(chosen);
    },
  );
}

/// A row that only says something.
class _Readout extends StatelessWidget {
  final String label, value;
  const _Readout(this.label, this.value);

  @override
  Widget build(BuildContext context) => _Findable(
    label: label,
    child: SizedBox(
      height: ConsoleLinkRow.heightOf(context),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceLg),
        child: Row(
          spacing: AppDesign.spaceMd,
          children: [
            Expanded(
              child: ConsoleText(
                label,
                role: ConsoleTextRole.rowLabel,
                weight: FontWeight.w500,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            Flexible(
              child: ConsoleText(
                value,
                role: ConsoleTextRole.controlLabel,
                tone: ConsoleTextTone.muted,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// A saved thing: its name, what it is, and keys for it at the end.
class _ItemRow extends StatelessWidget {
  final String name, detail;
  final List<Widget> keys;
  const _ItemRow({required this.name, this.detail = '', required this.keys});

  @override
  Widget build(BuildContext context) => ConsolePreferenceRow(
    label: name,
    description: detail.isEmpty ? null : detail,
    minHeight: ConsoleLinkRow.heightOf(context),
    inset: AppDesign.spaceLg,
    endAir: AppDesign.keyAir,
    trailing: Row(mainAxisSize: MainAxisSize.min, children: keys),
  );
}
