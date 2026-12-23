import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../text/console_text.dart';

/// A place to go as a picture with its name below, in the middle of whatever
/// room it is given. Tiles are the cells of a [ConsoleSectionGrid] with rows
/// of at least [leastHeight].
class ConsoleTile extends StatelessWidget {
  final String label;

  /// A line in small letters below the name. Its place is kept while it is
  /// empty.
  final String? detail;

  /// Scaled to the tile.
  final Widget icon;
  final VoidCallback? onTap;

  /// Why it cannot be used now.
  final String? reason;
  const ConsoleTile({
    super.key,
    required this.label,
    this.detail,
    required this.icon,
    required this.onTap,
    this.reason,
  });

  static double _nameHeight(BuildContext context) =>
      MediaQuery.textScalerOf(context).scale(AppDesign.sectionTitle) *
      AppDesign.textHeight;

  static double _detailHeight(BuildContext context) =>
      MediaQuery.textScalerOf(context).scale(AppDesign.caption) *
      AppDesign.textHeight;

  /// Room for the smallest picture, one line of the name and its detail.
  static double leastHeight(BuildContext context) =>
      AppDesign.space2xl +
      AppDesign.spaceSm * 3 +
      _nameHeight(context) +
      _detailHeight(context);

  @override
  Widget build(BuildContext context) {
    final off = onTap == null || reason != null;
    return Semantics(
      button: true,
      enabled: onTap != null,
      label: [
        [label, if (detail?.isNotEmpty == true) detail].join(': '),
        ?reason,
      ].join('. '),
      excludeSemantics: true,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          onTap: onTap,
          child: Opacity(
            opacity: off ? .4 : 1,
            child: Padding(
              padding: const EdgeInsets.all(AppDesign.spaceSm),
              child: LayoutBuilder(
                builder: (context, box) {
                  final room =
                      box.maxHeight -
                      AppDesign.spaceSm -
                      _nameHeight(context) -
                      (detail == null ? 0 : _detailHeight(context));
                  return Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      SizedBox.square(
                        dimension: math
                            .min(room * .5, box.maxWidth * .25)
                            .clamp(
                              math.min(AppDesign.space2xl, math.max(room, 0)),
                              AppDesign.touchTarget * 1.5,
                            )
                            .toDouble(),
                        child: FittedBox(child: icon),
                      ),
                      const SizedBox(height: AppDesign.spaceSm),
                      Flexible(
                        child: ConsoleText(
                          label,
                          role: ConsoleTextRole.sectionTitle,
                          textAlign: TextAlign.center,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      if (detail case final detail?)
                        SizedBox(
                          height: _detailHeight(context),
                          child: ConsoleText(
                            detail,
                            role: ConsoleTextRole.caption,
                            textAlign: TextAlign.center,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                    ],
                  );
                },
              ),
            ),
          ),
        ),
      ),
    );
  }
}
