import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../mixer/surface_layout.dart' show BarItem;
import '../ui/console.dart';

/// The places to go to during a show. They fill the page of a phone, so that
/// none of them is hard to hit, and stay together on a larger screen. All the rest is in Settings or in the page it is for.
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

  /// The most a tile takes of a large screen.
  static const _widest = AppDesign.touchTarget * 4.5;
  static const _tallest = AppDesign.touchTarget * 3.25;
  const WorkspaceHome({super.key, this.absent = const {}, required this.item});

  @override
  Widget build(BuildContext context) {
    final places = [
      for (final place in _places)
        if (!absent.contains(place)) place,
    ];
    return LayoutBuilder(
      builder: (context, box) {
        final size = MediaQuery.sizeOf(context);
        final least = ConsoleTile.leastHeight(context);
        if (size.width >= AppDesign.narrowBreakpoint &&
            !AppDesign.landscapePhone(size)) {
          final room = box.maxWidth - 2 * AppDesign.spaceMd;
          final columns = math.min(
            math.max(1, (places.length / 2).ceil()),
            math.max(1, (room / _widest).floor()),
          );
          return SingleChildScrollView(
            primary: false,
            padding: const EdgeInsets.all(AppDesign.spaceMd),
            child: ConstrainedBox(
              constraints: BoxConstraints(
                minHeight: math.max(0, box.maxHeight - 2 * AppDesign.spaceMd),
              ),
              child: Center(
                child: SizedBox(
                  width: math.min(room, columns * _widest),
                  child: ConsoleSections(
                    children: [
                      ConsoleSectionGrid(
                        columns: columns,
                        height: math.max(least, _tallest),
                        children: [for (final place in places) item(place)],
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
        }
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
                  least,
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
