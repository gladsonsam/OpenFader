import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../layout/console_key_grid.dart';
import '../layout/console_sections.dart';
import '../text/console_fit_text.dart';
import 'console_key.dart';

/// Names to turn on and off, each a key of its own. Those that are on are lit.
class ConsoleChoiceGrid<T> extends StatelessWidget {
  final List<(T, String)> options;
  final bool Function(T option) isOn;
  final ValueChanged<T> onTap;
  final int columns;
  const ConsoleChoiceGrid({
    super.key,
    required this.options,
    required this.isOn,
    required this.onTap,
    this.columns = 3,
  });

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(AppDesign.spaceSm),
    child: ConsoleKeyGrid(
      columns: columns,
      children: [
        for (final (option, name) in options)
          ConsoleKey(
            width: double.infinity,
            height: ConsoleSectionRow.heightOf(context),
            label: name,
            toggle: true,
            on: isOn(option),
            tone: ConsoleKeyTone.accent,
            horizontalPadding: AppDesign.spaceSm,
            onPressed: () => onTap(option),
            glyph: ConsoleFitText(
              [name],
              style: AppDesign.type(
                AppDesign.controlLabel,
                weight: FontWeight.w600,
              ),
            ),
          ),
      ],
    ),
  );
}
