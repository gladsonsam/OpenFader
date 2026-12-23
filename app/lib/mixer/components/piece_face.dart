import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

/// The face of a piece: the same panel for all but strips.
class PieceFace extends StatelessWidget {
  final bool selected;
  final Widget child;
  const PieceFace({super.key, this.selected = false, required this.child});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      position: DecorationPosition.foreground,
      decoration: BoxDecoration(
        borderRadius: AppDesign.radius,
        border: Border.all(
          color: selected ? p.selectedLine : p.panelLine,
          width: selected ? p.selectedWidth : 1,
        ),
      ),
      child: ClipRRect(
        borderRadius: AppDesign.radius,
        child: ColoredBox(color: p.panel, child: child),
      ),
    );
  }
}
