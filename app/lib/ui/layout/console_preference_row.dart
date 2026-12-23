import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

class ConsolePreferenceRow extends StatelessWidget {
  final String label;
  final String? description;
  final Widget trailing;
  final Color? foreground;
  final double minHeight;

  /// Empty space [trailing] has at its own right end, as an icon in a key.
  final double endAir;

  /// At both sides. None in a group, which has it already.
  final double inset;
  const ConsolePreferenceRow(
      {super.key,
      required this.label,
      this.description,
      required this.trailing,
      this.foreground,
      this.endAir = 0,
      this.inset = AppDesign.spaceMd,
      this.minHeight = AppDesign.readoutHeight});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Container(
      constraints: BoxConstraints(minHeight: minHeight),
      padding: EdgeInsets.fromLTRB(inset, AppDesign.spaceXs,
          math.max(0, inset - endAir), AppDesign.spaceXs),
      child: Row(children: [
        Expanded(
            child:
                Column(
                    // Level with what stands at the end, also in a taller row.
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
          Text(label,
              style: AppDesign.type(
                      wide ? AppDesign.rowLabel : AppDesign.controlLabel,
                      color: foreground ?? palette.text,
                      weight: FontWeight.w500)
                  .copyWith(height: 1.3)),
          if (description != null) ...[
            Text(description!,
                style: AppDesign.type(AppDesign.body, color: palette.mutedText)
                    .copyWith(height: 1.4)),
          ],
        ])),
        const SizedBox(width: AppDesign.spaceMd),
        trailing,
      ]),
    );
  }
}
