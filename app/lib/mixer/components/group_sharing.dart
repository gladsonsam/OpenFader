import 'package:material_ui/material_ui.dart';

import '../../core/monitor_group.dart';
import '../../ui/console.dart';

const notYourGroups = 'You may not change shared groups';

/// Asks once about the groups that are saved on this device only.
Future<void> offerGroupSharing(
  BuildContext context, {
  required List<MonitorGroup> Function() groups,
  required Future<void> Function(List<MonitorGroup> groups, bool share) decide,
}) async {
  try {
    final own = groups();
    if (own.isEmpty) return;
    final share = await showConsoleConfirmation(
      context,
      title: 'Share your groups?',
      message:
          '${own.map((group) => group.name).join(', ')}\n\n'
          'Every device of this mixer can then use them. Otherwise they stay on this device.',
      confirmLabel: 'Share',
    );
    await decide(own, share);
  } on MonitorGroupException catch (e) {
    if (context.mounted) showConsoleFeedback(context, e.message, problem: true);
  }
}

/// The entry in the menu of a group that is on this device only.
ConsoleMoreAction shareGroupAction(
  VoidCallback share, {
  required bool allowed,
}) => ConsoleMoreAction(
  'Share group',
  Icons.devices_outlined,
  (_) => share(),
  detail: 'For every device of this mixer',
  unavailableReason: allowed ? null : notYourGroups,
);
