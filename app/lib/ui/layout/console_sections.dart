import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../density.dart';

/// One surface for controls that belong together, like the panel of a strip:
/// flat sections from edge to edge with a hairline between them, instead of a
/// box around each.
class ConsoleSections extends StatelessWidget {
  final List<Widget> children;
  final bool selected;
  const ConsoleSections({
    super.key,
    required this.children,
    this.selected = false,
  });

  static const corners = BorderRadius.all(Radius.circular(AppDesign.spaceMd));

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      position: DecorationPosition.foreground,
      decoration: BoxDecoration(
        borderRadius: corners,
        border: Border.all(
          color: selected ? p.selectedLine : p.line,
          width: selected ? 1.5 : 1,
        ),
      ),
      child: Material(
        animationDuration: Duration.zero,
        color: p.well,
        borderRadius: corners,
        clipBehavior: Clip.antiAlias,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            for (final (index, child) in children.indexed) ...[
              if (index > 0) ColoredBox(color: p.line, child: const SizedBox(height: 1)),
              child,
            ],
          ],
        ),
      ),
    );
  }
}

/// Keys side by side in one section. Each child is an [Expanded] or has a
/// width of its own.
class ConsoleSectionRow extends StatelessWidget {
  final List<Widget> children;
  const ConsoleSectionRow({super.key, required this.children});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return SizedBox(
      height: ConsoleSectionRow.heightOf(context),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final (index, child) in children.indexed) ...[
            if (index > 0) ColoredBox(color: p.line, child: const SizedBox(width: 1)),
            child,
          ],
        ],
      ),
    );
  }

  static double heightOf(BuildContext context) =>
      ConsoleDensity.of(context).largeTargets
      ? AppDesign.controlHeight
      : AppDesign.touchTarget;
}
