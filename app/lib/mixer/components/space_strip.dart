import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';

/// An empty place between strips, as wide as one. [overlay] edits it.
class SpaceStrip extends StatelessWidget {
  final Widget? overlay;
  const SpaceStrip({super.key, this.overlay});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: palette.background,
        border: Border(right: BorderSide(color: palette.stripDivider)),
      ),
      child: overlay == null
          ? const SizedBox.expand()
          : Stack(
              fit: StackFit.expand,
              children: [
                Icon(Icons.space_bar, color: palette.mutedText),
                overlay!,
              ],
            ),
    );
  }
}
