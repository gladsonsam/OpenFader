part of 'layer_action_review.dart';

String _identity(SceneRemapTarget input) =>
    [plainKey(input.strip), if (input.name.trim().isNotEmpty) input.name, input.source].join(', ');

/// A name with its value beside it, and where it comes from under it.
Widget _inputLabel(
  BuildContext context,
  SceneRemapTarget input, {
  LayerValue? value,
  bool skipped = false,
  Color? color,
}) {
  final p = ConsolePalette.of(context);
  final name = input.name.trim();
  return Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Row(
        spacing: AppDesign.spaceSm,
        children: [
          Flexible(
            child: ConsoleShrink(
              child: Text(
                name.isEmpty ? plainKey(input.strip) : name,
                style: mixerType(
                  context,
                  AppDesign.controlLabel,
                  color: color,
                  weight: FontWeight.w600,
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ),
          if (value != null)
            Text(
              value.label,
              maxLines: 1,
              style: mixerType(
                context,
                AppDesign.smallLabel,
                color: skipped
                    ? p.mutedText
                    : value.value == false
                    ? p.amber
                    : p.text,
              ),
            ),
        ],
      ),
      ConsoleShrink(
        child: ConsoleText(
          name.isEmpty ? input.source : '${plainKey(input.strip)} · ${input.source}',
          role: ConsoleTextRole.caption,
          tone: ConsoleTextTone.muted,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      ),
    ],
  );
}

/// The picker and the readback name the two inputs in the same order: side by
/// side, or under each other where large text needs the width.
Widget _routeLabels(
  BuildContext context,
  SceneRemapTarget from,
  SceneRemapTarget? to, {
  LayerValue? value,
}) {
  final p = ConsolePalette.of(context);
  final source = _inputLabel(context, from, value: value, skipped: to == null);
  final target = to == null
      ? const ConsoleText(
          'Skip',
          role: ConsoleTextRole.controlLabel,
          tone: ConsoleTextTone.muted,
        )
      : _inputLabel(context, to, color: p.accent);
  Widget arrow(IconData icon) => Icon(
    icon,
    size: AppDesign.iconSize,
    color: to == null ? p.mutedText : p.accent,
  );
  if (consoleLargeText(context)) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceXs,
      children: [
        source,
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            arrow(Icons.subdirectory_arrow_right),
            Expanded(child: target),
          ],
        ),
      ],
    );
  }
  return Row(
    spacing: AppDesign.spaceSm,
    children: [
      Expanded(child: source),
      arrow(Icons.arrow_forward),
      Expanded(child: target),
    ],
  );
}

class _RemapPicker extends StatelessWidget {
  final SceneRemapMenu menu;
  final LayerField field;
  final Map<String, String> mapping;
  final void Function(String from, String? to) onChanged;
  const _RemapPicker({
    required this.menu,
    required this.field,
    required this.mapping,
    required this.onChanged,
  });

  Future<void> _choose(BuildContext anchor, String from, SceneRemapTarget? to) async {
    final p = ConsolePalette.of(anchor);
    final height = ConsoleSectionRow.twoLinesOf(anchor);
    // Strip keys cannot be empty. Closing the menu keeps the choice; Skip
    // removes it.
    final key = await showAnchoredMenu<String>(anchor, [
      PopupMenuItem(
        value: '',
        child: Row(
          children: [
            const Expanded(child: Text('Skip')),
            if (to == null) _check(p),
          ],
        ),
      ),
      for (final input in menu.destinations)
        if (menu.canMap(field, from, input.strip))
          _choice(anchor, input, to, height),
    ]);
    if (key != null && anchor.mounted) {
      onChanged(from, key.isEmpty ? null : key);
    }
  }

  static Widget _check(ConsolePalette p) => Icon(
    Icons.check,
    size: AppDesign.iconSize,
    color: p.accent,
    semanticLabel: 'Selected',
  );

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final inputs = menu.inputs[field]!;
    final targets = {for (final input in menu.destinations) input.strip: input};
    return ListView.separated(
      key: PageStorageKey((menu, field)),
      shrinkWrap: true,
      itemCount: inputs.length,
      separatorBuilder: (_, _) => const ConsoleSectionLine(),
      // The menu opens at the row, not at the list.
      itemBuilder: (_, index) => Builder(builder: (context) {
        final row = inputs[index];
        final from = (strip: row.action.strip, name: row.name, source: row.source);
        final to = targets[mapping[from.strip]];
        final enabled = to != null || mapping.length < menu.limit;
        final target = row.action.target;
        void choose() => _choose(context, from.strip, to);
        return Semantics(
          key: ValueKey((menu, field, from.strip)),
          container: true,
          button: true,
          enabled: enabled,
          excludeSemantics: true,
          label: '${_identity(from)}, ${target.label}',
          value: to == null ? 'Skip' : 'To ${_identity(to)}',
          hint: enabled ? 'Choose destination' : 'Selection full',
          onTap: enabled ? choose : null,
          child: InkWell(
            onTap: enabled ? choose : null,
            child: ConstrainedBox(
              constraints: BoxConstraints(
                minHeight: ConsoleSectionRow.twoLinesOf(context),
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                  vertical: AppDesign.spaceXs,
                ),
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    Expanded(
                      child: _routeLabels(context, from, to, value: target),
                    ),
                    ConsoleSelectArrow(
                      color: enabled ? p.text : p.disabledText,
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      }),
    );
  }

  PopupMenuItem<String> _choice(
    BuildContext context,
    SceneRemapTarget input,
    SceneRemapTarget? current,
    double height,
  ) {
    final p = ConsolePalette.of(context);
    final selected = input == current;
    final used = !selected && mapping.containsValue(input.strip);
    return PopupMenuItem(
      value: input.strip,
      enabled: !used,
      height: height,
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(
            child: _inputLabel(
              context,
              input,
              color: used ? p.mutedText : p.text,
            ),
          ),
          if (selected)
            _check(p)
          else if (used)
            const ConsoleText(
              'In use',
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
            ),
        ],
      ),
    );
  }
}

class _RemapExclusions extends StatelessWidget {
  final Map<String, String> excluded;
  const _RemapExclusions(this.excluded);

  @override
  Widget build(BuildContext context) {
    final reasons = <String, List<String>>{};
    for (final row in excluded.entries) {
      (reasons[row.value] ??= []).add(plainKey(row.key));
    }
    final detail = reasons.entries.map((e) => '${e.key} · ${e.value.join(', ')}').join('\n');
    return Tooltip(
      message: detail,
      child: Text(
        reasons.entries.map((e) => '${e.value.length} ${e.key.toLowerCase()}').join(' · '),
        style: mixerType(context, AppDesign.caption, color: ConsolePalette.of(context).mutedText),
      ),
    );
  }
}

class _RemapReceipt extends StatelessWidget {
  final SceneRemapTarget origin;
  final LayerActionRow row;
  final Widget marker;
  final String? status;
  final Color color;
  final bool highlight;
  const _RemapReceipt({
    required this.origin,
    required this.row,
    required this.marker,
    required this.status,
    required this.color,
    required this.highlight,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final to = (strip: row.action.strip, name: row.name, source: row.source);
    final value = row.action.target.label;
    final change = row.before == row.action.target ? value : '${row.before.label} → $value';
    return Semantics(
      container: true,
      excludeSemantics: true,
      label: '${_identity(origin)} to ${_identity(to)}',
      value: [change.replaceFirst(' → ', ' to '), ?status].join(', '),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceSm),
        child: Row(
          children: [
            marker,
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  _routeLabels(context, origin, to),
                  const SizedBox(height: AppDesign.spaceXs),
                  Wrap(
                    spacing: AppDesign.spaceSm,
                    children: [
                      Text(
                        change,
                        style: mixerType(context, 14, color: highlight ? p.amber : p.text),
                      ),
                      if (status != null)
                        Text(status!, style: mixerType(context, 13, color: color)),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
