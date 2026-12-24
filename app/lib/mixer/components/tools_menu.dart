import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../../widgets/channel_symbol.dart' show EffectsIcon;
import '../controller.dart';
import '../surface_layout.dart' show BarItem;
import 'bar_keys.dart';

/// The places to go to during a show. All the rest is in Settings or in the
/// page it is for.
const _places = [
  BarItem.effects,
  BarItem.scenes,
  BarItem.meters,
  BarItem.routing,
  BarItem.recorder,
  BarItem.monitor,
  BarItem.layout,
  BarItem.settings,
];

/// The list of the Tools key, beside it at [anchor].
Future<void> showTools(
  BuildContext anchor,
  MixerController controller,
  BarActions actions,
) {
  final open = actions.pageTitle;
  final activity = actions.activity;
  final last = actions.undo?.value;
  final access = actions.access;
  return showConsoleMore(anchor, [
    for (final item in actions.shown(_places))
      ConsoleMoreAction(
        item.label,
        BarItemIcon.data(item),
        (context) => barAction(context, item, controller, actions)?.call(),
        picture: item == BarItem.effects ? const EffectsIcon() : null,
        detail: item == BarItem.recorder ? activity?.label : null,
        color: item == BarItem.recorder ? activity?.color : null,
        on: open == item.label ? true : null,
        unavailableReason: actions.unavailable[item],
      ),
    if (last != null)
      ConsoleMoreAction(
        'Undo',
        Icons.undo,
        (_) => actions.onUndo?.call(),
        detail: last,
        apart: true,
      ),
    if (access != null)
      ConsoleMoreAction(
        access.label,
        access.icon,
        (_) => access.onOpen(),
        color: access.color,
        apart: last == null,
      ),
  ]);
}
