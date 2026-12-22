import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../motion.dart';

class ConsoleIconButton extends StatelessWidget {
  final String label;
  final VoidCallback? onPressed;
  final Widget child;
  final bool selected, filled;
  const ConsoleIconButton(
      {super.key,
      required this.label,
      required this.onPressed,
      required this.child,
      this.selected = false,
      this.filled = false});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return Semantics(
      button: true,
      excludeSemantics: true,
      enabled: onPressed != null,
      selected: selected,
      label: label,
      onTap: onPressed,
      child: Tooltip(
        message: label,
        child: SizedBox.square(
          dimension: AppDesign.touchTarget,
          child: ConsolePressFeedback(
              enabled: onPressed != null,
              child: Material(
                animationDuration: MediaQuery.disableAnimationsOf(context)
                    ? Duration.zero
                    : ConsoleMotion.state,
                color: selected
                    ? palette.selected
                    : filled
                        ? palette.chip
                        : Colors.transparent,
                shape: RoundedRectangleBorder(
                    borderRadius: AppDesign.actionCorners,
                    side: filled
                        ? BorderSide(
                            color: selected ? palette.accent : palette.line)
                        : BorderSide.none),
                child: InkWell(
                    onTap: onPressed,
                    borderRadius: AppDesign.actionCorners,
                    child: Center(
                        child: ConsoleDimmed(
                            dimmed: onPressed == null,
                            child: child))),
              )),
        ),
      ),
    );
  }
}

/// Dims [child]. A lone icon takes the fade in its color, because an opacity
/// layer costs an extra pass in every frame of the page.
class ConsoleDimmed extends StatelessWidget {
  final bool dimmed;
  final Widget child;
  const ConsoleDimmed({super.key, this.dimmed = true, required this.child});

  @override
  Widget build(BuildContext context) {
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : ConsoleMotion.state;
    final opacity = dimmed ? .4 : 1.0;
    if (child is! Icon) {
      return AnimatedOpacity(
          duration: duration, opacity: opacity, child: child);
    }
    return TweenAnimationBuilder<double>(
      duration: duration,
      tween: Tween(end: opacity),
      child: child,
      builder: (context, value, icon) => IconTheme.merge(
          data: IconThemeData(opacity: value), child: icon!),
    );
  }
}
