import 'package:material_ui/material_ui.dart';

import '../../design.dart';

/// Equal keys that do different things, each with a body of its own and a gap
/// around it.
class ConsoleKeyGrid extends StatelessWidget {
  final int columns;
  final List<Widget> children;
  const ConsoleKeyGrid({
    super.key,
    required this.columns,
    required this.children,
  });

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    spacing: AppDesign.spaceSm,
    children: [
      for (var row = 0; row < children.length; row += columns)
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            for (var i = row; i < row + columns; i++)
              Expanded(
                child: i < children.length ? children[i] : const SizedBox(),
              ),
          ],
        ),
    ],
  );
}
