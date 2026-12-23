import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../text/console_text.dart';

/// A place to go as a picture with its name below. Tiles are the cells of a
/// [ConsoleSectionGrid] with rows of [heightOf].
class ConsoleTile extends StatelessWidget {
  final String label;
  final Widget icon;
  final VoidCallback? onTap;

  /// Why it cannot be used now.
  final String? reason;
  const ConsoleTile({
    super.key,
    required this.label,
    required this.icon,
    required this.onTap,
    this.reason,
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
    final off = onTap == null || reason != null;
    return Semantics(
      button: true,
      enabled: onTap != null,
      label: [label, ?reason].join('. '),
      excludeSemantics: true,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          onTap: onTap,
          child: Opacity(
            opacity: off ? .4 : 1,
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
