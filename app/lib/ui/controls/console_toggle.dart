import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import 'console_key.dart';

/// On/off setting shown as a rubber key: lit and labelled On when set, matte
/// and labelled Off when not. Never a switch.
class ConsoleToggle extends StatelessWidget {
  final String label;
  final bool value;
  final ValueChanged<bool>? onChanged;
  const ConsoleToggle(
      {super.key,
      required this.label,
      required this.value,
      required this.onChanged});

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return ConsoleKey(
      label: value ? 'On' : 'Off',
      semanticLabel: label,
      toggle: true,
      on: value,
      tone: ConsoleKeyTone.accent,
      size: ConsoleKeySize.compact,
      width: wide ? AppDesign.toggleWidth : AppDesign.compactToggleWidth,
      horizontalPadding: AppDesign.spaceXs,
      onPressed: onChanged == null ? null : () => onChanged!(!value),
    );
  }
}
