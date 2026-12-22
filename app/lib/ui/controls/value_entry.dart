import 'package:material_ui/material_ui.dart';

/// Offers typing a value to the sliders below it. A slider makes itself the
/// focused control first, then calls [type] to open its number for editing.
class ValueEntry extends InheritedWidget {
  final VoidCallback type;
  const ValueEntry({super.key, required this.type, required super.child});

  static VoidCallback? of(BuildContext context) =>
      context.getInheritedWidgetOfExactType<ValueEntry>()?.type;

  @override
  bool updateShouldNotify(ValueEntry oldWidget) => false;
}
