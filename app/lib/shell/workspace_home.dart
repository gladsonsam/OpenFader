import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../mixer/surface_layout.dart' show BarItem;
import '../ui/console.dart';

/// The places to go to during a show. They fill the page, so that none of
/// them is hard to hit. All the rest is in Settings or in the page it is for.
class WorkspaceHome extends StatelessWidget {
  static const _places = [
    BarItem.effects,
    BarItem.scenes,
    BarItem.meters,
    BarItem.routing,
    BarItem.recorder,
    BarItem.monitor,
    BarItem.layout,
    BarItem.settings,
  ];

  /// What the mixer or this device does not have. A tile stays while the mixer
  /// is only away.
  final Set<BarItem> absent;

  /// The tile of a key that can also be in the toolbar or the sidebar.
  final Widget Function(BarItem item) item;
  const WorkspaceHome({super.key, this.absent = const {}, required this.item});

  @override
  Widget build(BuildContext context) {
    final places = [
      for (final place in _places)
        if (!absent.contains(place)) place,
    ];
    return LayoutBuilder(
      builder: (context, box) {
        // Two beside each other on an upright screen, else two rows.
        final columns = box.maxHeight > box.maxWidth
            ? 2
            : math.max(2, (places.length / 2).ceil());
        final rows = (places.length / columns).ceil();
        return SingleChildScrollView(
          primary: false,
          padding: const EdgeInsets.all(AppDesign.spaceMd),
          child: ConsoleSections(
            children: [
              ConsoleSectionGrid(
                columns: columns,
                height: math.max(
                  ConsoleTile.leastHeight(context),
                  ((box.maxHeight - 2 * AppDesign.spaceMd) / rows)
                      .floorToDouble(),
                ),
                fill: true,
                children: [for (final place in places) item(place)],
              ),
            ],
          ),
        );
      },
    );
  }
}
