import 'layout_file.dart';
import 'mixer_setup.dart';
import 'strip_layout.dart';
import 'surface_layout.dart';

/// Layouts to start from, by what someone does. Like a layout file they name
/// no mixer and no channel.
enum StartLayout {
  frontOfHouse('Front of house'),
  monitors('Monitors'),
  broadcast('Broadcast');

  final String label;
  const StartLayout(this.label);

  LayoutFile get file => switch (this) {
    // What every mixer has before it is edited.
    frontOfHouse => const LayoutFile(MixerSetup()),
    // Levels first, the mixes above the pages, and what talks to the stage,
    // opens the monitor page and copies a mix in the toolbar, on a phone too.
    // The pan row is where the main strip has its mix picker. All strips have
    // the same rows, so their faders line up.
    monitors => _monitors,
    // One mix that is watched and recorded: its keys first in the toolbar, and
    // the mixes above the pages. The strips show their EQ and dynamics.
    broadcast => _broadcast,
  };

  static final _monitors = () {
    const scope = 'any';
    final levels = StripLayout.monitor.withVisibility(StripElement.pan, true);
    return LayoutFile(
      MixerSetup(
        strips: {for (final kind in StripKind.values) kind: levels},
        surfaces: {
          scope: SurfaceLayout(
            sections: RailSection.order(const [RailSection.outputs]),
            toolbar: const [
              BarItem.talkback,
              BarItem.monitor,
              BarItem.mixTools,
              ...SurfaceLayout.defaultToolbar,
            ],
            barsChosen: true,
          ),
        },
      ).share(scope),
    );
  }();

  static final _broadcast = () {
    const scope = 'any';
    return LayoutFile(
      MixerSetup(
        surfaces: {
          scope: SurfaceLayout(
            sections: RailSection.order(const [RailSection.outputs]),
            toolbar: const [
              BarItem.meters,
              BarItem.recorder,
              ...SurfaceLayout.defaultToolbar,
            ],
          ),
        },
      ).share(scope),
    );
  }();
}
