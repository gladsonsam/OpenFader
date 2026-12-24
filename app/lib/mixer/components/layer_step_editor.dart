import 'package:material_ui/material_ui.dart';

import '../../core/layer_action.dart';
import '../../ui/console.dart';
import '../design.dart';

/// This editor receives only descriptors. It cannot invoke an action.
class LayerStepEditor extends StatelessWidget {
  final String main;
  final LayerActionMenu? menu;
  final List<LayerTarget> steps;
  final Map<String, String> names;

  /// Which strip a key is, such as "Ch 5".
  final String Function(String key) placeOf;
  final ValueChanged<List<LayerTarget>> onChanged;

  const LayerStepEditor({
    super.key,
    required this.main,
    required this.menu,
    required this.steps,
    required this.names,
    required this.placeOf,
    required this.onChanged,
  });

  String _label(String strip) {
    final name = names[strip]?.trim();
    if (name == null || name.isEmpty || name == strip) {
      return placeOf(strip);
    }
    final duplicate = names.entries.any(
      (e) => e.key != strip && e.value.trim().toLowerCase() == name.toLowerCase(),
    );
    return duplicate ? '$name · ${placeOf(strip)}' : name;
  }

  Widget _step(BuildContext context, LayerActionMenu menu, LayerTarget step) {
    final p = ConsolePalette.of(context);
    final choices = menu.choices(step.strip);
    final valid = choices.contains(step);
    final name = _label(step.strip);
    return Row(
      key: ValueKey(step.strip),
      spacing: AppDesign.spaceSm,
      children: [
        Expanded(
          child: Text(
            step.field == LayerField.fader ? '$main · $name' : name,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: mixerType(context, 14, color: valid ? p.text : p.amber),
          ),
        ),
        Builder(
          builder: (anchor) => ConsoleKey(
            label: valid ? step.target.label : 'Choose',
            semanticLabel: '$name, ${valid ? step.target.label : 'choose'}',
            width: AppDesign.touchTarget * 3,
            icon: valid ? _icon(step) : null,
            horizontalPadding: AppDesign.spaceSm,
            trailing: const ConsoleSelectArrow(),
            unavailableReason: 'Not available',
            onPressed: choices.isEmpty
                ? null
                : () async {
                    final next = await showAnchoredMenu<LayerTarget>(anchor, [
                      for (final option in choices)
                        PopupMenuItem(
                          value: option,
                          child: Row(
                            spacing: AppDesign.spaceSm,
                            children: [
                              Icon(
                                _icon(option),
                                size: AppDesign.iconSize,
                                color: option == step ? p.accent : p.mutedText,
                                semanticLabel: option.field == LayerField.fader
                                    ? '$main strip fader'
                                    : null,
                              ),
                              Expanded(
                                child: Text(
                                  option.target.label,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                              if (option == step)
                                Icon(
                                  Icons.check,
                                  size: AppDesign.iconSize,
                                  color: p.accent,
                                ),
                            ],
                          ),
                        ),
                    ]);
                    if (next == null) return;
                    onChanged(
                      orderedSteps([
                        for (final old in steps) old == step ? next : old,
                      ]),
                    );
                  },
          ),
        ),
        ConsoleIconButton(
          label: 'Remove $name',
          filled: true,
          onPressed: () =>
              onChanged(orderedSteps(steps.where((other) => step != other))),
          child: const Icon(Icons.close, size: AppDesign.iconSize),
        ),
      ],
    );
  }

  static IconData _icon(LayerTarget option) =>
      option.field == LayerField.fader
      ? Icons.tune
      : option.target.value == true
      ? Icons.volume_off_outlined
      : Icons.volume_up_outlined;

  @override
  Widget build(BuildContext context) {
    final options = menu;
    if (options == null) {
      // As high as the key that takes its place.
      return const ConsoleGroup(
        title: 'Actions',
        children: [
          SizedBox(
            height: AppDesign.touchTarget,
            child: Center(child: ConsoleBusyBar(busy: true)),
          ),
        ],
      );
    }
    // This mixer has none.
    if (options.unavailable != null && steps.isEmpty) {
      return const SizedBox.shrink();
    }
    final available = options.strips.difference(
      steps.map((s) => s.strip).toSet(),
    );
    return ConsoleGroup(
      title: 'Actions',
      children: [
        for (final step in steps) _step(context, options, step),
        if (steps.length < options.maxSteps && available.isNotEmpty)
          Builder(
            builder: (anchor) => ConsoleKey(
              label: 'Add strip',
              icon: Icons.add,
              expand: true,
              onPressed: () async {
                final strip = await showAnchoredMenu<String>(anchor, [
                  for (final strip in available)
                    PopupMenuItem(
                      value: strip,
                      child: Text(
                        _label(strip),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                ]);
                if (strip == null) return;
                onChanged(
                  orderedSteps([...steps, options.choices(strip).first]),
                );
              },
            ),
          ),
      ],
    );
  }
}
