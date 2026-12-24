import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_key.dart';
import '../overlays/console_more.dart';
import '../text/console_text.dart';
import 'console_sections.dart';

/// All processors of channels and outputs share this frame, so switching
/// between them moves nothing. The graph is sized from the page alone, never
/// from what is below. The page gives its height as the least height.
class ConsoleProcessorFrame extends StatelessWidget {
  final String title;
  final bool on;

  /// Null where the mixer has no switch for it.
  final VoidCallback? onToggle;

  /// In place of the switch and the title.
  final Widget? head;

  /// A key before the menu.
  final Widget? end;
  final List<ConsoleMoreAction> more;

  /// Null where the mixer tells too little to draw one.
  final Widget? graph;

  /// Under the graph, or beside it on a phone on its side. Each is a surface of
  /// its own. Without them the graph has the whole page.
  final List<Widget> panels;

  /// What the graph cannot show, below everything else.
  final String? note;
  const ConsoleProcessorFrame({
    super.key,
    required this.title,
    this.on = true,
    this.onToggle,
    this.head,
    this.end,
    this.more = const [],
    required this.graph,
    this.panels = const [],
    this.note,
  });

  /// Half of the page, so the controls below stay in reach.
  static double graphHeight(double page) => math.max(
    AppDesign.touchTarget * 4,
    page * .5 - AppDesign.controlBarMinHeight,
  );

  /// As much room over the key of the name as beside it.
  static double _headHeight(BuildContext context) => math.max(
    AppDesign.landscapePhone(MediaQuery.sizeOf(context))
        ? AppDesign.controlHeight
        : AppDesign.controlHeight + AppDesign.spaceMd,
    ConsoleSectionRow.heightOf(context),
  );

  /// The name of the processor over its graph.
  Widget _head(BuildContext context) => SizedBox(
    height: _headHeight(context),
    child: Padding(
      // In line with the panels below. The icons bring room of their own.
      padding: const EdgeInsets.only(
        left: AppDesign.spaceMd,
        right: AppDesign.spaceXs,
      ),
      child: Row(
        children: [
          Expanded(
            child:
                head ?? ConsoleProcessorName(title, on: on, onToggle: onToggle),
          ),
          ?end,
          ConsoleMoreKey(actions: more),
        ],
      ),
    ),
  );

  Widget _graphPanel(BuildContext context, double height) => ConsoleSections(
    children: [
      Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _head(context),
          if (graph case final graph?)
            SizedBox(
              height: height,
              // The signal moves in it many times a second.
              child: RepaintBoundary(
                child: Opacity(
                  opacity: on ? 1 : ConsolePalette.of(context).dimmed(.55),
                  child: graph,
                ),
              ),
            ),
        ],
      ),
    ],
  );

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, bounds) {
      final page = bounds.minHeight;
      final sideways = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
      final gap = sideways ? AppDesign.spaceSm : AppDesign.spaceMd;
      final whole = math.max(
        AppDesign.touchTarget * 3,
        page - _headHeight(context),
      );
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: gap,
        children: [
          if (sideways && graph != null && panels.isNotEmpty)
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: gap,
              children: [
                Expanded(child: _graphPanel(context, whole)),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    spacing: gap,
                    children: panels,
                  ),
                ),
              ],
            )
          else ...[
            _graphPanel(context, panels.isEmpty ? whole : graphHeight(page)),
            ...panels,
          ],
          if (note case final note?)
            ConsoleText(
              note,
              role: ConsoleTextRole.caption,
              tone: ConsoleTextTone.muted,
            ),
        ],
      );
    },
  );
}

/// The name of a processor on the key that turns it on and off.
class ConsoleProcessorName extends StatelessWidget {
  final String title;

  /// The spoken name of the key, where it says more than the title.
  final String? semanticLabel;
  final bool on;

  /// Null leaves only the name, unless [locked] tells that the key cannot be
  /// used now.
  final VoidCallback? onToggle;
  final bool locked;
  const ConsoleProcessorName(
    this.title, {
    super.key,
    this.semanticLabel,
    required this.on,
    required this.onToggle,
    this.locked = false,
  });

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.centerLeft,
    child: onToggle != null || locked
        ? ConsoleKey(
            label: title,
            semanticLabel: semanticLabel,
            toggle: true,
            // Never narrower than a touch target, which would move it in.
            horizontalPadding: AppDesign.spaceLg,
            size: AppDesign.landscapePhone(MediaQuery.sizeOf(context))
                ? ConsoleKeySize.compact
                : ConsoleKeySize.regular,
            on: on,
            unavailableReason: 'Not available now',
            onPressed: onToggle,
          )
        : ConsoleText(
            title,
            role: ConsoleTextRole.dialogTitle,
            weight: FontWeight.w500,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
  );
}
