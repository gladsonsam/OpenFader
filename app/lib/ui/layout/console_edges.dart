import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../text/console_text.dart';

/// Names the panel below it, or says something about it. Starts where the text
/// inside the panel starts.
class ConsoleSectionTitle extends StatelessWidget {
  final String text;

  /// Nothing above it to stand clear of.
  final bool first;
  const ConsoleSectionTitle(this.text, {super.key, this.first = false});

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(
      AppDesign.spaceMd,
      first ? 0 : AppDesign.spaceLg,
      AppDesign.spaceMd,
      AppDesign.spaceSm,
    ),
    child: ConsoleText(
      text,
      role: ConsoleTextRole.smallLabel,
      tone: ConsoleTextTone.muted,
      weight: FontWeight.w600,
    ),
  );
}

/// The name over the keys of a popover, in line with their left edge.
class ConsolePopoverTitle extends StatelessWidget {
  final String text;
  const ConsolePopoverTitle(this.text, {super.key});

  @override
  Widget build(BuildContext context) => Semantics(
    header: true,
    namesRoute: true,
    child: Padding(
      padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
      child: ConsoleText(
        text,
        role: ConsoleTextRole.smallLabel,
        tone: ConsoleTextTone.muted,
        weight: FontWeight.w600,
      ),
    ),
  );
}

/// The icon at the right end of a row. Leaves out the empty part of its box,
/// so arrows, signs, switches and values all stop at the same line.
class ConsoleEndIcon extends StatelessWidget {
  final IconData icon;

  /// Drawn in place of [icon] and just as large.
  final Widget? child;
  final Color? color;
  const ConsoleEndIcon(this.icon, {super.key, this.child, this.color});

  /// Share of the box to the right of the mark.
  static double _air(IconData icon) =>
      icon == Icons.chevron_right || icon == Icons.arrow_drop_down
      ? 7 / 24
      : icon == Icons.expand_more || icon == Icons.expand_less
      ? 6 / 24
      : icon == Icons.add || icon == Icons.close
      ? 5 / 24
      : 2 / 24;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.centerLeft,
    widthFactor: 1 - _air(icon),
    heightFactor: 1,
    child: child ?? Icon(icon, size: AppDesign.iconSize, color: color),
  );
}

/// Begins a search field in line with the icons and names of the rows below.
class ConsoleSearchIcon extends StatelessWidget {
  const ConsoleSearchIcon({super.key});

  @override
  Widget build(BuildContext context) => const Padding(
    padding: EdgeInsets.only(left: AppDesign.spaceMd, right: AppDesign.spaceSm),
    child: Icon(Icons.search, size: AppDesign.iconSize),
  );
}
