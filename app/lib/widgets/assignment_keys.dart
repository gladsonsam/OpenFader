import 'package:material_ui/material_ui.dart';

import '../core/assignment_queue.dart';
import '../core/channel_name.dart';
import '../ui/console.dart';

/// A channel and a group it can be in. [name] is on the key, [label] is
/// spoken.
typedef AssignmentKey = ({
  ChannelNameTarget target,
  String id,
  String name,
  String label,
});

/// Equal keys that put a channel in or out of a group. A key shows what the
/// mixer has reported, so one that is refused stays as it was.
class AssignmentKeys extends StatelessWidget {
  final ChannelNameStore store;
  final List<AssignmentKey> keys;

  /// The least of a key that has a name.
  final double nameWidth;
  const AssignmentKeys({
    super.key,
    required this.store,
    required this.keys,
    this.nameWidth = AppDesign.touchTarget * 2,
  });

  @override
  Widget build(BuildContext context) {
    final numbers = keys.every((key) => key.name.length <= 2);
    return ConsoleKeys(
      leastWidth: numbers ? AppDesign.touchTarget : nameWidth,
      most: numbers ? 8 : 6,
      fill: true,
      children: [for (final key in keys) _key(context, key)],
    );
  }

  Widget _key(BuildContext context, AssignmentKey key) {
    final (:target, :id, :name, :label) = key;
    final queue = AssignmentQueue.of(store);
    final member = store.assignmentForChannel(target, id);
    final reason = member == null
        ? 'Not read yet'
        : queue.running
        ? null
        : store.assignmentEditError(target, id);
    final paired = store.channelEditContext(target, id)?.paired == true;
    return ConsoleKey(
      width: double.infinity,
      height: ConsoleSectionRow.heightOf(context),
      label: name,
      semanticLabel: paired ? '$label, linked pair' : label,
      toggle: true,
      on: member == true,
      outlined: true,
      horizontalPadding: AppDesign.spaceXs,
      unavailableReason: reason,
      onPressed: reason != null
          ? null
          : () => queue.toggle(target, id, (error) {
              if (context.mounted) {
                showConsoleFeedback(context, error, problem: true);
              }
            }),
      glyph: ConsoleFitText(
        [name],
        wrap: true,
        style: AppDesign.type(AppDesign.controlLabel, weight: FontWeight.w600),
      ),
    );
  }
}

/// The groups that a channel can be in, by kind.
class ChannelGroups extends StatelessWidget {
  final ChannelNameStore store;
  final ChannelNameTarget target;
  const ChannelGroups({super.key, required this.store, required this.target});

  @override
  Widget build(BuildContext context) {
    final kinds = <String, List<AssignmentKey>>{};
    for (final choice in store.assignmentsForChannel(target)) {
      (kinds[choice.kind] ??= []).add((
        target: target,
        id: choice.id,
        name: choice.short,
        label: choice.label.contains(choice.short)
            ? choice.label
            : '${choice.label}, ${choice.short}',
      ));
    }
    if (kinds.isEmpty) {
      return const ConsoleText('Assignments are no longer available.');
    }
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        for (final MapEntry(key: kind, value: keys) in kinds.entries)
          Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceXs,
            children: [
              Semantics(
                header: true,
                child: ConsoleText(
                  kind,
                  role: ConsoleTextRole.smallLabel,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              AssignmentKeys(store: store, keys: keys),
            ],
          ),
      ],
    );
  }
}
