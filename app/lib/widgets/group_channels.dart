import 'package:material_ui/material_ui.dart';

import '../core/channel_name.dart';
import '../ui/console.dart';
import 'assignment_keys.dart';

/// The channels that can be in the group [id], in the order of the mixer. A
/// tap switches one in or out.
class GroupChannels extends StatelessWidget {
  final ChannelNameStore store;
  final String id;
  final List<NamedStrip> strips;

  /// Null where what is around the keys says it.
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

  static String _name(NamedStrip strip) {
    final name = strip.name.trim();
    return name.isEmpty || name == strip.number
        ? strip.number
        : '${strip.number} $name';
  }

  @override
  Widget build(BuildContext context) {
    final keys = AssignmentKeys(
      store: store,
      nameWidth: AppDesign.touchTarget * 3,
      keys: [
        for (final strip in strips)
          if (store.captureNameTarget(strip.channel) case final target?)
            (target: target, id: id, name: _name(strip), label: _name(strip)),
      ],
    );
    return switch (title) {
      final title? => ConsoleGroup(title: title, children: [keys]),
      null => keys,
    };
  }
}
