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
                        child: AnimatedOpacity(
                            duration: MediaQuery.disableAnimationsOf(context)
                                ? Duration.zero
                                : ConsoleMotion.state,
                            opacity: onPressed == null ? .4 : 1,
                            child: child))),
              )),
        ),
      ),
    );
  }
}
