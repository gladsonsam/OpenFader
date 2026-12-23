import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// Groups under each other, in as many columns as the width has room for. Each
/// is as tall as it needs. Once placed, a group keeps its column when others
/// grow.
class ConsoleGroupColumns extends MultiChildRenderObjectWidget {
  /// Of a column at the usual text size.
  final double leastWidth;
  final int most;
  const ConsoleGroupColumns({
    super.key,
    this.leastWidth = AppDesign.inlineLabelWidth + AppDesign.touchTarget * 5,
    this.most = 3,
    required super.children,
  });

  double _least(BuildContext context) =>
      MediaQuery.textScalerOf(context).scale(leastWidth);

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderColumns(_least(context), most);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderColumns)
        ..least = _least(context)
        ..most = most;
}

class _ColumnData extends ContainerBoxParentData<RenderBox> {}

class _RenderColumns extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _ColumnData>,
        RenderBoxContainerDefaultsMixin<RenderBox, _ColumnData> {
  _RenderColumns(this._least, this._most);

  static const _gap = AppDesign.spaceMd;

  double _least;
  set least(double value) {
    if (value == _least) return;
    _least = value;
    markNeedsLayout();
  }

  int _most;
  set most(int value) {
    if (value == _most) return;
    _most = value;
    markNeedsLayout();
  }

  /// The column of each group, and for how many columns that was chosen.
  List<int> _places = const [];
  int _placedIn = 0;

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _ColumnData) child.parentData = _ColumnData();
  }

  int _columns(double width) => width.isFinite
      ? ((width + _gap) / (_least + _gap)).floor().clamp(
          1,
          math.max(1, math.min(_most, childCount)),
        )
      : 1;

  static double _across(double width, int columns) =>
      (width - _gap * (columns - 1)) / columns;

  /// Goes through the groups with the height of each. Returns the height of
  /// all.
  double _place(
    double width,
    double Function(RenderBox child, double width) heightOf, {
    void Function(RenderBox child, Offset at)? put,
    bool keep = false,
  }) {
    final columns = _columns(width);
    final across = _across(width, columns);
    final known = _placedIn == columns && _places.length == childCount;
    final heights = List<double>.filled(columns, 0);
    final places = <int>[];
    var index = 0;
    for (var child = firstChild; child != null; child = childAfter(child)) {
      final height = heightOf(child, across);
      // The shortest so far, the first of them where they are level.
      var column = 0;
      if (known) {
        column = _places[index];
      } else {
        for (var i = 1; i < columns; i++) {
          if (heights[i] < heights[column]) column = i;
        }
      }
      final top = heights[column] == 0 ? 0.0 : heights[column] + _gap;
      put?.call(child, Offset(column * (across + _gap), top));
      if (height > 0) heights[column] = top + height;
      places.add(column);
      index++;
    }
    if (keep && !known) {
      _places = places;
      _placedIn = columns;
    }
    return heights.fold(0, math.max);
  }

  @override
  void performLayout() {
    final width = constraints.maxWidth;
    final height = _place(
      width,
      (child, width) {
        child.layout(BoxConstraints.tightFor(width: width), parentUsesSize: true);
        return child.size.height;
      },
      put: (child, at) => (child.parentData! as _ColumnData).offset = at,
      keep: true,
    );
    size = constraints.constrain(Size(width, height));
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) => constraints.constrain(
    Size(
      constraints.maxWidth,
      _place(
        constraints.maxWidth,
        (child, width) =>
            child.getDryLayout(BoxConstraints.tightFor(width: width)).height,
      ),
    ),
  );

  @override
  double computeMinIntrinsicHeight(double width) =>
      _place(width, (child, width) => child.getMinIntrinsicHeight(width));

  @override
  double computeMaxIntrinsicHeight(double width) =>
      _place(width, (child, width) => child.getMaxIntrinsicHeight(width));

  @override
  double computeMinIntrinsicWidth(double height) => _widest(
    (child) => child.getMinIntrinsicWidth(double.infinity),
  );

  @override
  double computeMaxIntrinsicWidth(double height) => _widest(
    (child) => child.getMaxIntrinsicWidth(double.infinity),
  );

  double _widest(double Function(RenderBox child) widthOf) {
    var widest = 0.0;
    for (var child = firstChild; child != null; child = childAfter(child)) {
      widest = math.max(widest, widthOf(child));
    }
    return widest;
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) =>
      defaultHitTestChildren(result, position: position);

  @override
  void paint(PaintingContext context, Offset offset) =>
      defaultPaint(context, offset);
}
