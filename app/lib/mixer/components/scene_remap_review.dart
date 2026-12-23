part of 'layer_action_review.dart';

String _identity(SceneRemapTarget input) =>
    [input.strip, if (input.name.trim().isNotEmpty) input.name, input.source].join(', ');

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
      Wrap(
        spacing: 7,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text(
            name.isEmpty ? input.strip : name,
            style: mixerType(context, 15, color: color, weight: FontWeight.w600),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          if (value != null)
            Text(
              value.label,
              style: mixerType(
                context,
                13,
                color: skipped
                    ? p.mutedText
                    : value.value == false
                    ? p.amber
                    : p.text,
              ),
            ),
        ],
      ),
      Text(
        name.isEmpty ? input.source : '${input.strip} · ${input.source}',
        style: mixerType(context, 12, color: p.mutedText),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
    ],
  );
}

/// The picker and readback use the same left-to-right channel identities.
Widget _routeLabels(
  BuildContext context,
  SceneRemapTarget from,
  SceneRemapTarget? to, {
  LayerValue? value,
  bool enabled = true,
}) {
  final p = ConsolePalette.of(context);
  return Row(
    children: [
      Expanded(
        child: _inputLabel(context, from, value: value, skipped: to == null),
      ),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 8),
        child: Icon(Icons.arrow_forward, size: 18, color: to == null ? p.mutedText : p.accent),
      ),
      Expanded(
        child: to == null
            ? Text('Skip', style: mixerType(context, 15, color: p.mutedText))
            : _inputLabel(context, to, color: p.accent),
      ),
      if (value != null)
        Icon(Icons.expand_more, size: 18, color: enabled ? p.mutedText : p.disabledText),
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

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final inputs = menu.inputs[field]!;
    final targets = {for (final input in menu.destinations) input.strip: input};
    return ListView.separated(
      key: PageStorageKey((menu, field)),
      shrinkWrap: true,
      itemCount: inputs.length,
      separatorBuilder: (_, _) => Divider(color: p.line, height: 1),
      itemBuilder: (context, index) {
        final row = inputs[index];
        final from = (strip: row.action.strip, name: row.name, source: row.source);
        final to = targets[mapping[from.strip]];
        final enabled = to != null || mapping.length < menu.limit;
        final target = row.action.target;
        return Semantics(
          container: true,
          child: PopupMenuButton<String>(
            key: ValueKey((menu, field, from.strip)),
            color: p.panel,
            enabled: enabled,
            popUpAnimationStyle: AnimationStyle.noAnimation,
            tooltip: enabled ? 'Choose destination' : 'Selection full',
            initialValue: to?.strip ?? '',
            onSelected: (key) => onChanged(from.strip, key.isEmpty ? null : key),
            itemBuilder: (_) => [
              // Strip keys cannot be empty. Dismissing the menu retains
              // the current choice. Skip explicitly removes the mapping.
              PopupMenuItem(
                value: '',
                child: Row(
                  children: [
                    const Expanded(child: Text('Skip')),
                    if (to == null) Icon(Icons.check, size: 18, color: p.accent),
                  ],
                ),
              ),
              for (final input in menu.destinations)
                if (menu.canMap(field, from.strip, input.strip)) _choice(context, input, to, p),
            ],
            child: Semantics(
              excludeSemantics: true,
              label: '${_identity(from)}, ${target.label}',
              value: to == null ? 'Skip' : 'To ${_identity(to)}',
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 8),
                child: _routeLabels(context, from, to, value: target, enabled: enabled),
              ),
            ),
          ),
        );
      },
    );
  }

  PopupMenuItem<String> _choice(
    BuildContext context,
    SceneRemapTarget input,
    SceneRemapTarget? current,
    ConsolePalette p,
  ) {
    final selected = input == current;
    final used = !selected && mapping.containsValue(input.strip);
    return PopupMenuItem(
      value: input.strip,
      enabled: !used,
      height: 54,
      child: Row(
        children: [
          Expanded(child: _inputLabel(context, input, color: used ? p.mutedText : p.text)),
          if (selected)
            Icon(Icons.check, size: 18, color: p.accent, semanticLabel: 'Selected')
          else if (used)
            Text('In use', style: mixerType(context, 12, color: p.mutedText)),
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
      (reasons[row.value] ??= []).add(row.key);
    }
    final detail = reasons.entries.map((e) => '${e.key} · ${e.value.join(', ')}').join('\n');
    return Tooltip(
      message: detail,
      child: Text(
        reasons.entries.map((e) => '${e.value.length} ${e.key.toLowerCase()}').join(' · '),
        style: mixerType(context, 12, color: ConsolePalette.of(context).mutedText),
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
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Row(
          children: [
            marker,
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  _routeLabels(context, origin, to),
                  const SizedBox(height: 4),
                  Wrap(
                    spacing: 10,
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
