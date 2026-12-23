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
  final ValueChanged<List<LayerTarget>> onChanged;

  const LayerStepEditor({
    super.key,
    required this.main,
    required this.menu,
    required this.steps,
    required this.names,
    required this.onChanged,
  });

  String _label(String strip) {
    final name = names[strip]?.trim();
    if (name == null || name.isEmpty || name == strip) return strip;
    final duplicate = names.entries.any(
      (e) => e.key != strip && e.value.trim().toLowerCase() == name.toLowerCase(),
    );
    return duplicate ? '$name · $strip' : name;
  }

  Widget _step(BuildContext context, LayerActionMenu menu, LayerTarget step) {
    final p = ConsolePalette.of(context);
    final choices = menu.choices(step.strip);
    final valid = choices.contains(step);
    final name = _label(step.strip);
    return Row(
      key: ValueKey(step.strip),
      children: [
        Expanded(
          child: Text(
            step.field == LayerField.fader ? '$main · $name' : name,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: mixerType(context, 14, color: valid ? p.text : p.amber),
          ),
        ),
        const SizedBox(width: AppDesign.spaceSm),
        if (choices.isEmpty)
          Text('–', style: mixerType(context, 13, color: p.amber))
        else
          SizedBox(
            width: 142,
            child: DropdownButton<LayerTarget>(
              isExpanded: true,
              value: valid ? step : null,
              hint: const Text('Choose'),
              items: [
                for (final option in choices)
                  DropdownMenuItem(
                    value: option,
                    child: Row(
                      children: [
                        Icon(
                          option.field == LayerField.fader
                              ? Icons.tune
                              : option.target.value == true
                              ? Icons.volume_off_outlined
                              : Icons.volume_up_outlined,
                          size: AppDesign.removeIconSize,
                          color: option.target.value == false ? p.amber : p.bus,
                          semanticLabel: option.field == LayerField.fader ? '$main strip fader' : null,
                        ),
                        const SizedBox(width: AppDesign.spaceSm),
                        Flexible(
                          child: Text(
                            option.target.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: mixerType(context, 14),
                          ),
                        ),
                      ],
                    ),
                  ),
              ],
              onChanged: (next) {
                if (next == null) return;
                onChanged(orderedSteps([for (final old in steps) old == step ? next : old]));
              },
            ),
          ),
        ConsoleIconButton(
          label: 'Remove $name',
          onPressed: () => onChanged(orderedSteps(steps.where((other) => step != other))),
          child: const Icon(Icons.remove_circle_outline, size: AppDesign.iconSize),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final options = menu;
    if (options == null) {
      // As high as the row that takes its place.
      return const SizedBox(
        height: 56,
        child: Center(child: ConsoleBusyBar(busy: true)),
      );
    }
    final available = options.strips.difference(steps.map((s) => s.strip).toSet());
    final reason = options.unavailable;
    if (reason != null && steps.isEmpty) {
      return Text(reason, style: mixerType(context, 13, color: p.mutedText));
    }
    return ExpansionTile(
      tilePadding: EdgeInsets.zero,
      initiallyExpanded: steps.isNotEmpty,
      leading: Icon(Icons.playlist_play, color: p.bus),
      title: Text(
        steps.isEmpty ? 'Actions' : 'Actions · ${steps.length}',
        style: mixerType(context, 15),
      ),
      children: [
        for (final step in steps) _step(context, options, step),
        if (steps.length < options.maxSteps && available.isNotEmpty)
          DropdownButton<String>(
            hint: const Text('Add strip'),
            isExpanded: true,
            items: [
              for (final strip in available)
                DropdownMenuItem(
                  value: strip,
                  child: Text(_label(strip), maxLines: 1, overflow: TextOverflow.ellipsis),
                ),
            ],
            onChanged: (strip) {
              if (strip == null) return;
              onChanged(orderedSteps([...steps, options.choices(strip).first]));
            },
          ),
      ],
    );
  }
}
