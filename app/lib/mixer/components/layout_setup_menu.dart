import 'package:material_ui/material_ui.dart';

import '../../core/plain_error.dart';
import '../../settings/prefs.dart';
import '../../ui/console.dart';
import '../controller.dart';

/// The named layouts of this mixer beside [anchor]. A tap uses one.
Future<void> showLayoutSetups(
  BuildContext anchor,
  MixerController controller,
) async {
  final prefs = PrefsService.instance;
  final scope = controller.mixerScope;
  final now = prefs.layoutSetup(scope);
  final chosen = await showAnchoredMenu(anchor, [
    for (final setup in prefs.layoutSetups(scope))
      CheckedPopupMenuItem(
        value: setup,
        checked: setup.id == now,
        child: Text(setup.name, maxLines: 1, overflow: TextOverflow.ellipsis),
      ),
  ]);
  if (chosen == null ||
      chosen.id == now ||
      controller.edit.active ||
      controller.mixerScope != scope) {
    return;
  }
  ConsoleNotice notice;
  try {
    await prefs.useLayoutSetup(scope, chosen.id);
    notice = ConsoleNotice('“${chosen.name}” is in use', icon: Icons.check);
  } catch (error) {
    notice = ConsoleNotice(
      plainError(error),
      icon: Icons.error_outline,
      problem: true,
    );
  }
  if (anchor.mounted) showConsoleNotice(anchor, notice);
}
