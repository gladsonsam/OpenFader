import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../mixer/surface_layout.dart' show BarItem;
import '../ui/console.dart';

/// The places to go to during a show, each a tile of its own. All the rest is in Settings or in the page it is for.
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

  /// Takes back the last change of the mix. It comes after the places.
  final Widget undo;

  /// The most a tile takes of a large screen.
  static const _widest = AppDesign.touchTarget * 4.5;
  static const _tallest = AppDesign.touchTarget * 3.25;
  static const _phoneHeight = AppDesign.touchTarget * 2.25;
  const WorkspaceHome({
    super.key,
    this.absent = const {},
    required this.item,
    required this.undo,
  });

  @override
  Widget build(BuildContext context) {
    final tiles = [
      for (final place in _places)
        if (!absent.contains(place)) item(place),
      undo,
    ];
    return LayoutBuilder(
      builder: (context, box) {
        final size = MediaQuery.sizeOf(context);
        final phone =
            size.width < AppDesign.narrowBreakpoint ||
            AppDesign.landscapePhone(size);
        const gap = AppDesign.spaceMd;
        final room = box.maxWidth - 2 * gap;
        final half = math.max(1, (tiles.length / 2).ceil());
        // Two beside each other on an upright phone, else two rows.
        final columns = phone
            ? box.maxHeight > box.maxWidth
                  ? 2
                  : math.max(2, half)
            : math.min(
                half,
                math.max(1, ((room + gap) / (_widest + gap)).floor()),
              );
        final share = ((room - (columns - 1) * gap) / columns).floorToDouble();
        final width = phone ? share : math.min(share, _widest);
        final height = math.max(
          ConsoleTile.leastHeight(context),
          phone ? _phoneHeight : _tallest,
        );
        final grid = SizedBox(
          width: columns * width + (columns - 1) * gap,
          child: Wrap(
            spacing: gap,
            runSpacing: gap,
            children: [
              for (final tile in tiles)
                SizedBox(
                  width: width,
                  child: ConsoleSections(
                    children: [SizedBox(height: height, child: tile)],
                  ),
                ),
            ],
          ),
        );
        return SingleChildScrollView(
          primary: false,
          padding: const EdgeInsets.all(gap),
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minHeight: phone ? 0 : math.max(0, box.maxHeight - 2 * gap),
            ),
            child: phone ? grid : Center(child: grid),
          ),
        );
      },
    );
  }
}
