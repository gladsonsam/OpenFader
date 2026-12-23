import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// Takes taps up to [reach] above and below the child as if they were on it.
/// What is painted stays as low as the child.
class TapReach extends SingleChildRenderObjectWidget {
  final double reach;
  const TapReach({super.key, required this.reach, required super.child});

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderTapReach(EdgeInsets.symmetric(vertical: reach));

  @override
  void updateRenderObject(BuildContext context, RenderPadding renderObject) =>
      renderObject.padding = EdgeInsets.symmetric(vertical: reach);
}

class _RenderTapReach extends RenderPadding {
  _RenderTapReach(EdgeInsets padding) : super(padding: padding);

  @override
  bool hitTest(BoxHitTestResult result, {required Offset position}) {
    if (super.hitTest(result, position: position)) return true;
    final child = this.child;
    if (child == null || !size.contains(position)) return false;
    final inside = Offset(position.dx, child.size.center(Offset.zero).dy);
    return result.addWithRawTransform(
      transform: MatrixUtils.forceToPoint(inside),
      position: inside,
      hitTest: (result, position) => child.hitTest(result, position: position),
    );
  }
}
