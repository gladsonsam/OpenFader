import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../text/console_fit_text.dart';
import '../text/console_row_name.dart';
import '../text/console_shrink.dart';
import '../text/console_text.dart';
import 'console_key.dart';
import 'console_select.dart';
import 'console_switch.dart';

/// A choice in a group: its name, and a key with the value that opens the
/// others.
class ConsoleChoiceRow extends StatelessWidget {
  final String label, value;

  /// What a screen reader calls it, where [label] needs its surroundings.
  final String? semanticLabel;

  /// Told on a tap while nothing can be chosen.
  final String? unavailableReason;
  final VoidCallback? onTap;
  const ConsoleChoiceRow({
    super.key,
    required this.label,
    required this.value,
    required this.onTap,
    this.semanticLabel,
    this.unavailableReason,
  });

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      ConsoleRowName(label, width: AppDesign.inlineLabelWidth),
      Expanded(
        child: ConsoleKey(
          expand: true,
          label: value,
          semanticLabel: '${semanticLabel ?? label}, $value',
          unavailableReason: unavailableReason,
          glyph: ConsoleSelectFace(value),
          onPressed: onTap,
        ),
      ),
    ],
  );
}

/// Something that is on or off in a group: its name and its switch.
class ConsoleSwitchRow extends StatelessWidget {
  final String label;
  final String? semanticLabel;
  final bool value;
  final ValueChanged<bool>? onChanged;
  const ConsoleSwitchRow({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      Expanded(child: ConsoleRowName(label)),
      ConsoleSwitch(
        label: semanticLabel ?? label,
        value: value,
        onChanged: onChanged,
      ),
    ],
  );
}

/// A few choices side by side in a group, behind their name. All of them are
/// seen, and one tap is enough. Where the keys have no room for their words the
/// name goes above them, and where that is not enough they are stacked.
class ConsoleChoicesRow<T> extends StatelessWidget {
  final String label;
  final List<(T, String)> options;
  final T? selected;

  /// Told on a tap while nothing can be chosen.
  final String? unavailableReason;

  /// What a screen reader calls it, where [label] needs its surroundings.
  final String? semanticLabel;
  final ValueChanged<T>? onSelected;
  const ConsoleChoicesRow({
    super.key,
    required this.label,
    required this.options,
    required this.selected,
    required this.onSelected,
    this.unavailableReason,
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) => _ChoicesPlace(
    longest: options.fold(
      0,
      (most, option) => math.max(
        most,
        consoleTextWidth(
          context,
          option.$2,
          AppDesign.type(AppDesign.controlLabel, weight: FontWeight.w600),
        ).ceilToDouble(),
      ),
    ),
    children: [
      ConsoleRowName(label),
      for (final (value, name) in options)
        ConsoleKey(
          expand: true,
          toggle: true,
          on: value == selected,
          outlined: true,
          label: name,
          semanticLabel: '${semanticLabel ?? label}, $name',
          unavailableReason: unavailableReason,
          horizontalPadding: AppDesign.spaceSm,
          onPressed: switch (onSelected) {
            final change? => () {
              if (value != selected) change(value);
            },
            null => null,
          },
        ),
    ],
  );
}

/// Places the name of a [ConsoleChoicesRow], its first child, and the keys.
class _ChoicesPlace extends MultiChildRenderObjectWidget {
  /// The width of the longest word on a key.
  final double longest;
  const _ChoicesPlace({required this.longest, required super.children});

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderChoices(longest);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderChoices).longest = longest;
}

class _ChoiceData extends ContainerBoxParentData<RenderBox> {}

class _RenderChoices extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _ChoiceData>,
        RenderBoxContainerDefaultsMixin<RenderBox, _ChoiceData> {
  _RenderChoices(this._longest);

  static const _gap = AppDesign.spaceSm;
  static const _name = AppDesign.inlineLabelWidth;

  double _longest;
  set longest(double value) {
    if (value == _longest) return;
    _longest = value;
    markNeedsLayout();
  }

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _ChoiceData) child.parentData = _ChoiceData();
  }

  int get _keys => childCount - 1;

  /// The width of all keys with [word] and [air] at each side of it.
  double _across(double word, double air) =>
      _keys * (word + 2 * air) + _gap * (_keys - 1);

  /// Goes through the children with the size of each. Returns the height.
  double _place(
    double width,
    double Function(RenderBox child, double width) heightOf, {
    void Function(RenderBox child, Offset at)? put,
  }) {
    final name = firstChild!;
    final beside = width - _name - _gap >= _across(_longest, AppDesign.spaceSm);
    // Words get a little smaller before the keys are stacked.
    final stacked =
        !beside &&
        width < _across(_longest * ConsoleShrink.least, AppDesign.spaceSm);
    final left = beside ? _name + _gap : 0.0;
    final each = stacked
        ? width
        : math.max(0.0, (width - left - _gap * (_keys - 1)) / _keys);
    final nameHeight = heightOf(name, beside ? _name : width);
    final heights = <double>[];
    for (var key = childAfter(name); key != null; key = childAfter(key)) {
      heights.add(heightOf(key, each));
    }
    final tallest = heights.fold(beside ? nameHeight : 0.0, math.max);
    final top = beside ? 0.0 : nameHeight + AppDesign.spaceXs;
    put?.call(name, Offset(0, beside ? (tallest - nameHeight) / 2 : 0));
    var index = 0;
    var down = top;
    for (var key = childAfter(name); key != null; key = childAfter(key)) {
      final height = heights[index];
      put?.call(
        key,
        stacked
            ? Offset(0, down)
            : Offset(
                left + index * (each + _gap),
                top + (tallest - height) / 2,
              ),
      );
      down += height + AppDesign.spaceXs;
      index++;
    }
    return stacked ? down - AppDesign.spaceXs : top + tallest;
  }

  double _wide(BoxConstraints room) => room.hasBoundedWidth
      ? room.maxWidth
      : getMaxIntrinsicWidth(double.infinity);

  @override
  void performLayout() {
    final width = _wide(constraints);
    final height = _place(width, (child, width) {
      child.layout(BoxConstraints.tightFor(width: width), parentUsesSize: true);
      return child.size.height;
    }, put: (child, at) => (child.parentData! as _ChoiceData).offset = at);
    size = constraints.constrain(Size(width, height));
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) {
    final width = _wide(constraints);
    return constraints.constrain(
      Size(
        width,
        _place(
          width,
          (child, width) =>
              child.getDryLayout(BoxConstraints.tightFor(width: width)).height,
        ),
      ),
    );
  }

  @override
  double computeMinIntrinsicHeight(double width) =>
      _place(width, (child, width) => child.getMinIntrinsicHeight(width));

  @override
  double computeMaxIntrinsicHeight(double width) =>
      _place(width, (child, width) => child.getMaxIntrinsicHeight(width));

  @override
  double computeMinIntrinsicWidth(double height) =>
      _longest * ConsoleShrink.least + 2 * AppDesign.spaceSm;

  /// Enough for the usual air of a key, with the name beside them.
  @override
  double computeMaxIntrinsicWidth(double height) =>
      _name + _gap + _across(_longest, AppDesign.spaceMd);

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) =>
      defaultHitTestChildren(result, position: position);

  @override
  void paint(PaintingContext context, Offset offset) =>
      defaultPaint(context, offset);
}

/// What the mixer only tells: its name and the value.
class ConsoleReadoutRow extends StatelessWidget {
  final String label, value;
  const ConsoleReadoutRow({
    super.key,
    required this.label,
    required this.value,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    label: '$label, $value',
    excludeSemantics: true,
    child: ConstrainedBox(
      constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Expanded(child: ConsoleRowName(label)),
          Expanded(
            child: ConsoleText(
              value,
              role: ConsoleTextRole.controlLabel,
              weight: FontWeight.w600,
              textAlign: TextAlign.end,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    ),
  );
}
