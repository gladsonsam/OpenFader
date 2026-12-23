import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// A standard switch for preferences, with an accessible name and touch target.
class ConsoleSwitch extends StatelessWidget {
  const ConsoleSwitch({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final String label;
  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) => Semantics(
    label: label,
    child: ConstrainedBox(
      constraints: const BoxConstraints(
        minWidth: AppDesign.touchTarget,
        minHeight: AppDesign.touchTarget,
      ),
      child: Switch(
        value: value,
        onChanged: onChanged,
        // Rows bring the space around it.
        padding: EdgeInsets.zero,
        materialTapTargetSize: MaterialTapTargetSize.padded,
      ),
    ),
  );
}
