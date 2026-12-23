import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';

class ConsolePreferenceRow extends StatelessWidget {
  final String label;
  final String? description;
  final Widget trailing;
  final Color? foreground;
  final double minHeight;
  const ConsolePreferenceRow(
      {super.key,
      required this.label,
      this.description,
      required this.trailing,
      this.foreground,
      this.minHeight = AppDesign.readoutHeight});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Container(
      constraints: BoxConstraints(minHeight: minHeight),
      padding: const EdgeInsets.symmetric(
          horizontal: AppDesign.spaceMd, vertical: AppDesign.spaceXs),
      child: Row(children: [
        Expanded(
            child:
                Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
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
