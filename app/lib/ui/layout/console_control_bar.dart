import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// A toolbar grows around its contents rather than squeezing controls into a
/// fixed height. Vertical breathing room is owned here, outside hit targets.
class ConsoleControlBar extends StatelessWidget {
  const ConsoleControlBar({
    super.key,
    required this.child,
    this.minHeight = AppDesign.controlBarMinHeight,
    this.startAir = 0,
    this.endAir = 0,
    this.verticalPadding = AppDesign.spaceSm,
    this.decoration,
  }) : assert(verticalPadding >= 0);

  final Widget child;
  final double minHeight;

  /// Empty space the first and last key bring themselves. The rest makes up
  /// the edge that the bar shares with the panels below it.
  final double startAir, endAir;
  final double verticalPadding;
  final Decoration? decoration;

  @override
  Widget build(BuildContext context) => Container(
    constraints: BoxConstraints(
      minHeight: minHeight < AppDesign.touchTarget + 2 * verticalPadding
          ? AppDesign.touchTarget + 2 * verticalPadding
          : minHeight,
    ),
    padding: EdgeInsets.fromLTRB(
      AppDesign.spaceMd - startAir,
      verticalPadding,
      AppDesign.spaceMd - endAir,
      verticalPadding,
    ),
    decoration: decoration,
    child: child,
  );
}
