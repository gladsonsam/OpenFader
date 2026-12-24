import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../text/console_text.dart';
import 'console_sections.dart';

/// Controls for one thing on a surface of its own, under its name. Pages
/// stack groups with [AppDesign.spaceMd] between them.
class ConsoleGroup extends StatelessWidget {
  final String title;

  /// One quiet line under the name.
  final String? note;

  /// A switch or a key at the right of the name.
  final Widget? end;
  final List<Widget> children;

  /// Under the controls, from edge to edge: what opens the rest.
  final List<Widget> rows;
  const ConsoleGroup({
    super.key,
    required this.title,
    this.note,
    this.end,
    this.children = const [],
    this.rows = const [],
  });

  @override
  Widget build(BuildContext context) => ConsoleSections(
    // The controls stay inside the padding, away from the corners.
    clip: rows.isNotEmpty,
    children: [
      Padding(
        // A switch or key is taller than the name and brings room of its own,
        // so the names of all groups keep the same place. Alone, it has the
        // same room above and below.
        padding: end == null
            ? AppDesign.panelPadding
            : children.isEmpty
            ? AppDesign.panelPadding.copyWith(
                top: AppDesign.spaceSm,
                bottom: AppDesign.spaceSm,
              )
            : AppDesign.panelPadding.copyWith(top: AppDesign.spaceXs),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ConsoleGroupTitle(title, note: note, end: end),
            for (final (index, child) in children.indexed) ...[
              if (index > 0 || end == null)
                const SizedBox(height: AppDesign.spaceSm),
              child,
            ],
          ],
        ),
      ),
      ...rows,
    ],
  );
}

/// A [ConsoleGroup] in a page that builds a long list as it scrolls.
class ConsoleGroupSliver extends StatelessWidget {
  final String title;

  /// As in [ConsoleGroup].
  final String? note;
  final Widget? end;
  final Widget sliver;
  const ConsoleGroupSliver({
    super.key,
    required this.title,
    this.note,
    this.end,
    required this.sliver,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedSliver(
      decoration: BoxDecoration(
        color: p.well,
        borderRadius: ConsoleSections.corners,
        border: Border.all(color: p.panelLine),
      ),
      sliver: SliverPadding(
        padding: end == null
            ? AppDesign.panelPadding
            : AppDesign.panelPadding.copyWith(top: AppDesign.spaceXs),
        sliver: SliverMainAxisGroup(
          slivers: [
            SliverPadding(
              padding: EdgeInsets.only(
                bottom: end == null ? AppDesign.spaceSm : 0,
              ),
              sliver: SliverToBoxAdapter(
                child: ConsoleGroupTitle(title, note: note, end: end),
              ),
            ),
            sliver,
          ],
        ),
      ),
    );
  }
}

/// The name of a [ConsoleGroup], also for a surface that holds a long list.
class ConsoleGroupTitle extends StatelessWidget {
  final String title;
  final String? note;
  final Widget? end;
  const ConsoleGroupTitle(this.title, {super.key, this.note, this.end});

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      Expanded(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: AppDesign.spaceXs,
          children: [
            Semantics(
              header: true,
              child: ConsoleText(
                title,
                role: ConsoleTextRole.dialogTitle,
                weight: FontWeight.w500,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            if (note case final note?)
              ConsoleText(
                note,
                role: ConsoleTextRole.smallLabel,
                tone: ConsoleTextTone.muted,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
          ],
        ),
      ),
      ?end,
    ],
  );
}

/// Keys of equal width with a gap between them, in as many rows as they need.
/// Each child fills the width it is given.
class ConsoleKeys extends StatelessWidget {
  /// Below this a name gets too little room.
  final double leastWidth;

  /// Null for as many as have room for a name.
  final int? columns;

  /// In one row, where [columns] is null.
  final int most;

  /// As wide as the surface, however wide that is.
  final bool fill;
  final List<Widget> children;
  const ConsoleKeys({
    super.key,
    this.leastWidth = AppDesign.touchTarget * 3,
    this.columns,
    this.most = 4,
    this.fill = false,
    required this.children,
  });

  @override
  Widget build(BuildContext context) => switch (columns) {
    final columns? => _rows(columns),
    null => LayoutBuilder(
      builder: (context, box) {
        final least = MediaQuery.textScalerOf(context).scale(leastWidth);
        final fit =
            ((box.maxWidth + AppDesign.spaceSm) / (least + AppDesign.spaceSm))
                .floor()
                .clamp(1, most);
        final rows = (children.length / fit).ceil();
        // Four keys where three fit are two rows of two.
        return _rows(rows == 0 ? 1 : (children.length / rows).ceil());
      },
    ),
  };

  /// A key grows with its surface up to this.
  static const _widest = AppDesign.touchTarget * 8;

  Widget _rows(int columns) => fill
      ? _grid(columns)
      : Align(
          alignment: Alignment.centerLeft,
          heightFactor: 1,
          child: ConstrainedBox(
            constraints: BoxConstraints(
              // One key alone still fills a dialog.
              maxWidth: math.max(AppDesign.dialogMaxWidth, columns * _widest),
            ),
            child: _grid(columns),
          ),
        );

  Widget _grid(int columns) => Column(
    mainAxisSize: MainAxisSize.min,
    spacing: AppDesign.spaceSm,
    children: [
      for (var from = 0; from < children.length; from += columns)
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (var i = from; i < from + columns; i++)
              Expanded(
                child: i < children.length
                    ? children[i]
                    : const SizedBox.shrink(),
              ),
          ],
        ),
    ],
  );
}
