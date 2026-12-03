import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// A toolbar grows around its contents rather than squeezing controls into a
/// fixed height. Vertical breathing room is owned here, outside hit targets.
class ConsoleControlBar extends StatelessWidget {
  const ConsoleControlBar({
    super.key,
    required this.child,
    this.minHeight = AppDesign.controlBarMinHeight,
    this.horizontalPadding = AppDesign.spaceSm,
    this.verticalPadding = AppDesign.spaceSm,
    this.decoration,
  }) : assert(verticalPadding >= 0);

  final Widget child;
  final double minHeight;
  final double horizontalPadding;
  final double verticalPadding;
  final Decoration? decoration;

  @override
  Widget build(BuildContext context) => Container(
    constraints: BoxConstraints(
      minHeight: minHeight < AppDesign.touchTarget + 2 * verticalPadding
          ? AppDesign.touchTarget + 2 * verticalPadding
          : minHeight,
    ),
    padding: EdgeInsets.symmetric(
      horizontal: horizontalPadding,
      vertical: verticalPadding,
    ),
    decoration: decoration,
    child: child,
  );
}
