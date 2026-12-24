import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../density.dart';
import '../text/console_text.dart';

/// One surface for controls that belong together, like the panel of a strip:
/// flat sections from edge to edge with a hairline between them, instead of a
/// box around each.
class ConsoleSections extends StatelessWidget {
  final List<Widget> children;
  final bool selected;

  /// Whether the corners cut what lies on them. Rows and keys that reach the
  /// edge need it. Without it a meter or graph inside paints for less.
  final bool clip;
  const ConsoleSections({
    super.key,
    required this.children,
    this.selected = false,
    this.clip = true,
  });

  static const corners = BorderRadius.all(
    Radius.circular(AppDesign.panelRadius),
  );

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    // Read as a whole before the panel beside it.
    return Semantics(
      container: true,
      explicitChildNodes: true,
      child: DecoratedBox(
      position: DecorationPosition.foreground,
      decoration: BoxDecoration(
        borderRadius: corners,
        border: Border.all(
          color: selected ? p.selectedLine : p.panelLine,
          width: selected ? p.selectedWidth : 1,
        ),
      ),
      child: Material(
        animationDuration: Duration.zero,
        color: p.well,
        borderRadius: corners,
        clipBehavior: clip ? Clip.antiAlias : Clip.none,
        child: ConsoleSectionColumn(children: children),
      ),
      ),
    );
  }
}

/// The inside of one section: controls under each other, clear of its edges.
class ConsoleSectionBody extends StatelessWidget {
  final List<Widget> children;
  const ConsoleSectionBody({super.key, required this.children});

  @override
  Widget build(BuildContext context) => Padding(
    padding: AppDesign.panelPadding,
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceSm,
      children: children,
    ),
  );
}

/// The name at the left of a [ConsoleSectionRow], for the control behind it.
class ConsoleSectionLabel extends StatelessWidget {
  final String label;
  final double width;
  const ConsoleSectionLabel(
    this.label, {
    super.key,
    this.width = AppDesign.touchTarget * 2,
  });

  @override
  Widget build(BuildContext context) => Container(
    width: width,
    padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
    alignment: Alignment.centerLeft,
    child: ExcludeSemantics(
      child: ConsoleText(
        label,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
    ),
  );
}

/// The hairline between two sections or two rows of a list in one.
class ConsoleSectionLine extends StatelessWidget {
  const ConsoleSectionLine({super.key});

  @override
  Widget build(BuildContext context) => ColoredBox(
    color: ConsolePalette.of(context).line,
    child: const SizedBox(height: 1),
  );
}

/// Rows of [ConsoleSections] that belong together, such as a list that scrolls
/// inside a panel.
class ConsoleSectionColumn extends StatelessWidget {
  final List<Widget> children;
  const ConsoleSectionColumn({super.key, required this.children});

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      for (final (index, child) in children.indexed) ...[
        if (index > 0) const ConsoleSectionLine(),
        child,
      ],
    ],
  );
}

/// Keys side by side in one section. Each child is an [Expanded] or has a
/// width of its own.
class ConsoleSectionRow extends StatelessWidget {
  final List<Widget> children;

  /// Instead of one touch target. Keys in the row need it too.
  final double? height;
  const ConsoleSectionRow({super.key, this.height, required this.children});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return SizedBox(
      height: height ?? ConsoleSectionRow.heightOf(context),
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

  /// Of a row with a name and a smaller line under it.
  static double twoLinesOf(BuildContext context) => math.max(
    AppDesign.touchTarget + AppDesign.spaceMd,
    MediaQuery.textScalerOf(context)
                .scale(AppDesign.controlLabel + AppDesign.caption) *
            1.3 +
        AppDesign.spaceSm,
  );

  static double heightOf(BuildContext context) => math.max(
    ConsoleDensity.of(context).largeTargets
        ? AppDesign.controlHeight
        : AppDesign.touchTarget,
    // A line of large text.
    MediaQuery.textScalerOf(context).scale(AppDesign.controlLabel) * 1.3 +
        AppDesign.spaceLg,
  );
}

