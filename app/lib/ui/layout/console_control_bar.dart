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
    this.decoration,
  });

  final Widget child;
  final double minHeight;
  final double horizontalPadding;
  final Decoration? decoration;

  @override
  Widget build(BuildContext context) => Container(
    constraints: BoxConstraints(
      minHeight: minHeight < AppDesign.controlBarMinHeight
          ? AppDesign.controlBarMinHeight
          : minHeight,
    ),
    padding: EdgeInsets.symmetric(
      horizontal: horizontalPadding,
      vertical: AppDesign.spaceSm,
    ),
    decoration: decoration,
    child: child,
  );
}
