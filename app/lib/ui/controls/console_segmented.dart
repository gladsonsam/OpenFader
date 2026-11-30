import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import 'console_key.dart';

/// Horizontal row of rubber keys that share the width equally; the selected
/// key is on. Use for switching between sibling views of one page.
class ConsoleTabStrip<T> extends StatelessWidget {
  final List<(T, String)> tabs;
  final T selected;
  final ValueChanged<T> onSelected;
  const ConsoleTabStrip({
    super.key,
    required this.tabs,
    required this.selected,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    return Row(
      spacing: AppDesign.spaceSm,
      children: [
        for (final (value, label) in tabs)
          Expanded(
            child: ConsoleKey(
              label: label,
              toggle: true,
              on: value == selected,
              tone: ConsoleKeyTone.accent,
              expand: true,
              onPressed: () {
                if (value != selected) onSelected(value);
              },
            ),
          ),
      ],
    );
  }
}
