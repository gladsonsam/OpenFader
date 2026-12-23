import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// Makes a line of text smaller where it does not fit its place, down to four
/// fifths of the normal size. Only then is it cut off. Unlike a text that
/// measures itself, it can stand where the size of its parent depends on it.
class ConsoleShrink extends SingleChildRenderObjectWidget {
  const ConsoleShrink({super.key, required Widget super.child});

  /// The least size, against the normal one.
  static const least = .8;

  static double _least(BuildContext context) =>
      least / math.max(1, MediaQuery.textScalerOf(context).scale(100) / 100);

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderShrink(_least(context));

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderShrink).least = _least(context);
}

class _RenderShrink extends RenderProxyBox {
  _RenderShrink(this._least);

  double _least;
  set least(double value) {
    if (value == _least) return;
    _least = value;
    markNeedsLayout();
  }

  double _scale = 1;

  BoxConstraints _roomy(BoxConstraints room) => BoxConstraints(
    minWidth: room.minWidth,
    maxWidth: room.maxWidth / _least,
    minHeight: room.minHeight,
    maxHeight: room.maxHeight,
  );

  static double _scaleOf(Size child, BoxConstraints room) =>
      child.width <= room.maxWidth ? 1 : room.maxWidth / child.width;

  @override
  Size computeDryLayout(BoxConstraints constraints) {
    final size = child?.getDryLayout(_roomy(constraints)) ?? Size.zero;
    return constraints.constrain(size * _scaleOf(size, constraints));
  }

  @override
  double? computeDryBaseline(BoxConstraints constraints, TextBaseline baseline) {
    final roomy = _roomy(constraints);
    final line = child?.getDryBaseline(roomy, baseline);
    if (line == null) return null;
    final size = child!.getDryLayout(roomy);
    final scale = _scaleOf(size, constraints);
    final height = constraints.constrain(size * scale).height;
    return (height - size.height * scale) / 2 + line * scale;
  }

  @override
  void performLayout() {
    final child = this.child;
    if (child == null) {
      size = constraints.smallest;
      return;
    }
    child.layout(_roomy(constraints), parentUsesSize: true);
    _scale = _scaleOf(child.size, constraints);
    size = constraints.constrain(child.size * _scale);
  }

  Matrix4 get _transform => Matrix4.identity()
    ..translateByDouble(0, (size.height - child!.size.height * _scale) / 2, 0, 1)
    ..scaleByDouble(_scale, _scale, 1, 1);

  @override
  double? computeDistanceToActualBaseline(TextBaseline baseline) {
    final line = child?.getDistanceToActualBaseline(baseline);
    return line == null
        ? null
        : (size.height - child!.size.height * _scale) / 2 + line * _scale;
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    if (_scale == 1) return super.paint(context, offset);
    layer = context.pushTransform(
      needsCompositing,
      offset,
      _transform,
      super.paint,
      oldLayer: layer as TransformLayer?,
    );
  }

  @override
  void applyPaintTransform(RenderBox child, Matrix4 transform) {
    if (_scale != 1) transform.multiply(_transform);
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) =>
      child != null &&
      result.addWithPaintTransform(
        transform: _scale == 1 ? null : _transform,
        position: position,
        hitTest: (result, position) => child!.hitTest(result, position: position),
      );
}
