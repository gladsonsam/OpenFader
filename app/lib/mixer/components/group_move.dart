import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';

/// What moves all members of a group, in one row under its name. On a phone on
/// its side the name gives way to the list above it.
class GroupMove extends StatelessWidget {
  final List<Widget> children;
  const GroupMove({super.key, required this.children});

  @override
  Widget build(BuildContext context) {
    final row = SizedBox(
      height: ConsoleSectionRow.heightOf(context),
      child: Row(spacing: AppDesign.spaceSm, children: children),
    );
    return AppDesign.landscapePhone(MediaQuery.sizeOf(context))
        ? ConsoleSections(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                  vertical: AppDesign.spaceSm,
                ),
                child: row,
              ),
            ],
          )
        : ConsoleGroup(title: 'Move together', children: [row]);
  }
}
