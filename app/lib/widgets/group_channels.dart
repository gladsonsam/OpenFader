import 'package:material_ui/material_ui.dart';

import '../core/assignment_queue.dart';
import '../core/channel_name.dart';
import '../ui/console.dart';

/// The channels that can be in the group [id], in the order of the mixer. A
/// tap switches one in or out.
class GroupChannels extends StatelessWidget {
  final ChannelNameStore store;
  final String id;
  final List<NamedStrip> strips;

  /// Null where what is around the list says it.
  final String? title;
  const GroupChannels({
    super.key,
    required this.store,
    required this.id,
    required this.strips,
    this.title = 'Channels',
  });

  /// Those of [groups] that the mixer can put in the group [id].
  static List<NamedStrip> of(
    ChannelNameStore store,
    String id,
    List<NamedStrips> groups,
  ) => [
    for (final group in groups)
      for (final strip in group.strips)
        if (store.captureNameTarget(strip.channel) case final target?
            when target.channel == strip.channel &&
                store
                    .assignmentsForChannel(target, includeUnknown: true)
                    .any((choice) => choice.id == id))
          strip,
  ];

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final least = MediaQuery.textScalerOf(
        context,
      ).scale(AppDesign.touchTarget * 5);
      final columns = (box.maxWidth / least).floor().clamp(1, 4);
      final rows = [
        for (var at = 0; at < strips.length; at += columns)
          ConsoleSectionRow(
            children: [
              for (var i = at; i < at + columns; i++)
                Expanded(
                  child: i < strips.length
                      ? _row(context, strips[i])
                      : const SizedBox.shrink(),
                ),
            ],
          ),
      ];
      return switch (title) {
        final title? => ConsoleGroup(title: title, rows: rows),
        null => ConsoleSections(children: rows),
      };
    },
  );

  Widget _row(BuildContext context, NamedStrip strip) {
    final queue = AssignmentQueue.of(store);
    final target = store.captureNameTarget(strip.channel);
    final member = target == null
        ? null
        : store.assignmentForChannel(target, id);
    final reason = target == null || member == null
        ? 'Not read yet'
        : queue.running
        ? null
        : store.assignmentEditError(target, id);
    final name = strip.name.trim();
    // The reason comes on a tap.
    return ConsoleReasonTap(
      reason: reason,
      child: ConsoleCheckRow(
        label: name.isEmpty || name == strip.number
            ? strip.number
            : '${strip.number}  $name',
        checked: member ?? false,
        onTap: target == null || reason != null
            ? null
            : () => queue.toggle(target, id, (error) {
                if (context.mounted) {
                  showConsoleFeedback(context, error, problem: true);
                }
              }),
      ),
    );
  }
}
