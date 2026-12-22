import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../motion.dart';
import '../text/console_text.dart';

/// A place to go as a picture with its name below. Tiles stand in a grid of
/// equal cells of [heightOf] each.
class ConsoleTile extends StatelessWidget {
  final String label;
  final Widget icon;
  final VoidCallback? onTap;
  const ConsoleTile({
    super.key,
    required this.label,
    required this.icon,
    required this.onTap,
  });

  /// Three stand beside each other on the narrowest phone.
  static const widest = AppDesign.touchTarget * 3;

  /// Room for the picture and two lines of the name.
  static double heightOf(BuildContext context) =>
      AppDesign.touchTarget +
      MediaQuery.textScalerOf(context).scale(AppDesign.caption) * 4;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      button: true,
      enabled: onTap != null,
      label: label,
      excludeSemantics: true,
      child: ConsolePressFeedback(
        enabled: onTap != null,
        child: Material(
          color: p.panel,
          clipBehavior: Clip.antiAlias,
          shape: RoundedRectangleBorder(
            borderRadius: AppDesign.radius,
            side: BorderSide(color: p.line),
          ),
          child: InkWell(
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.all(AppDesign.spaceSm),
              child: Column(
                children: [
                  SizedBox(
                    height: AppDesign.spaceXl * 1.5,
                    child: Center(
                      child: IconTheme.merge(
                        data: IconThemeData(
                          size: AppDesign.spaceXl,
                          color: p.text,
                        ),
                        child: icon,
                      ),
                    ),
                  ),
                  Expanded(
                    child: Center(
                      child: ConsoleText(
                        label,
                        role: ConsoleTextRole.smallLabel,
                        textAlign: TextAlign.center,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
