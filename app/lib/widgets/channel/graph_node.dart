import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

/// Interaction state of a draggable graph node.
/// rest: base radius; focused: selected or last touched, accent focus ring;
/// held: being dragged, enlarged by [AppDesign.graphNodeHeldScale].
enum GraphNodeState { rest, focused, held }

double graphNodeBaseRadius({bool compact = false}) => compact
    ? AppDesign.graphNodeRadiusCompact
    : AppDesign.graphNodeRadius;

/// Painted radius of a node body for [state].
double graphNodeRadiusFor(GraphNodeState state, {bool compact = false}) =>
    graphNodeBaseRadius(compact: compact) *
    (state == GraphNodeState.held ? AppDesign.graphNodeHeldScale : 1);

/// Shared draggable graph node used by every graph.
void paintGraphNode(
  Canvas canvas,
  ConsolePalette palette,
  Offset centre, {
  required String label,
  required Color ringColor,
  GraphNodeState state = GraphNodeState.rest,
  bool compact = false,
  bool dimmed = false,
}) {
  final radius = graphNodeRadiusFor(state, compact: compact);
  final active = state != GraphNodeState.rest;
  if (active) {
    canvas.drawCircle(
        centre,
        radius + AppDesign.graphNodeFocusGap,
        Paint()
          ..color = palette.accent
          ..style = PaintingStyle.stroke
          ..strokeWidth = AppDesign.graphNodeFocusStroke);
  }
  canvas.drawCircle(centre, radius, Paint()..color = palette.chip);
  canvas.drawCircle(
      centre,
      radius,
      Paint()
        ..color = ringColor.withValues(alpha: dimmed ? .35 : 1)
        ..style = PaintingStyle.stroke
        ..strokeWidth = active
            ? AppDesign.graphNodeRingStrokeFocused
            : AppDesign.graphNodeRingStroke);
  final text = TextPainter(
      text: TextSpan(
          text: label,
          style: AppDesign.type(
              AppDesign.graphNodeLabel *
                  (state == GraphNodeState.held
                      ? AppDesign.graphNodeHeldScale
                      : 1),
              color: palette.text,
              weight: FontWeight.w500)),
      textDirection: TextDirection.ltr)
    ..layout();
  text.paint(canvas, centre - Offset(text.width / 2, text.height / 2));
}
