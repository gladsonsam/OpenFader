import 'package:flutter/widgets.dart';

import 'console_text.dart';

/// The name of a control at the left of its row in a group. The control tells
/// it to a screen reader itself.
class ConsoleRowName extends StatelessWidget {
  final String label;

  /// Null for as wide as its place.
  final double? width;
  final ConsoleTextRole role;
  const ConsoleRowName(
    this.label, {
    super.key,
    this.width,
    this.role = ConsoleTextRole.body,
  });

  @override
  Widget build(BuildContext context) => SizedBox(
    width: width,
    child: ExcludeSemantics(
      child: ConsoleText(
        label,
        role: role,
        tone: ConsoleTextTone.muted,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
    ),
  );
}
