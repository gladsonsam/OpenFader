import 'layout_file.dart';
import 'mixer_setup.dart';
import 'strip_layout.dart';
import 'surface_layout.dart';

/// Layouts to start from, by what someone does. Like a layout file they name
/// no mixer and no channel.
enum StartLayout {
  frontOfHouse('Front of house'),
  monitors('Monitors');

  final String label;
  const StartLayout(this.label);

  LayoutFile get file => switch (this) {
    // What every mixer has before it is edited.
    frontOfHouse => const LayoutFile(MixerSetup()),
    // Levels first, and the mixes above the pages. A mix keeps its EQ and
    // compressor in view.
    monitors => _monitors,
  };

  static final _monitors = () {
    const scope = 'any';
    final levels = StripLayout.monitor;
    final mix = levels
        .withVisibility(StripElement.processing, true)
        .copyWith(previews: {StripPreview.eq, StripPreview.comp});
    return LayoutFile(
      MixerSetup(
        strips: {
          StripKind.input: levels,
          StripKind.bus: mix,
          StripKind.main: mix,
        },
        surfaces: {
          scope: SurfaceLayout(
            sections: RailSection.order(const [RailSection.outputs]),
          ),
        },
      ).share(scope),
    );
  }();
}
