import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

/// Interaction state of a draggable graph node.
/// rest: base radius; focused: selected or last touched, accent focus ring;
/// held: being dragged, see [paintGraphNodeGuides].
enum GraphNodeState { rest, focused, held }

double graphNodeBaseRadius({bool compact = false}) => compact
    ? AppDesign.graphNodeRadiusCompact
    : AppDesign.graphNodeRadius;

/// Two lines through the value of a held node to the edges of [plot]. A finger
/// covers the node, the lines still show where it is.
void paintGraphNodeGuides(Canvas canvas, Offset at, Rect plot, Color color) {
  final line = Paint()
    ..color = color.withValues(alpha: .7)
    ..strokeWidth = 1;
  canvas
    ..drawLine(Offset(at.dx, plot.top), Offset(at.dx, plot.bottom), line)
    ..drawLine(Offset(plot.left, at.dy), Offset(plot.right, at.dy), line);
}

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
  final radius = graphNodeBaseRadius(compact: compact);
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
              AppDesign.graphNodeLabel,
              color: palette.text,
              weight: FontWeight.w500)),
      textDirection: TextDirection.ltr)
    ..layout();
  text.paint(canvas, centre - Offset(text.width / 2, text.height / 2));
}
