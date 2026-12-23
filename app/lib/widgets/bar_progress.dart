import 'package:material_ui/material_ui.dart';

import '../ui/console.dart';

/// Something that goes on, or how it ended, over the readout of the toolbar.
class BarProgress extends StatelessWidget {
  final String text;
  final bool pending, warning;

  /// How far it is, from 0 to 1. Null where that is not known.
  final double? value;

  /// Opens what the text is about.
  final VoidCallback? onTap;

  /// The keys, also for the narrow sidebar of a phone on its side.
  final Widget Function(bool narrow) action;
  const BarProgress({
    super.key,
    required this.text,
    required this.pending,
    required this.warning,
    required this.action,
    this.value,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final lines = SingleChildScrollView(
      // A number that counts does not start the text again.
      key: ValueKey(value == null ? text : null),
      primary: false,
      padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceXs),
      child: Semantics(
        liveRegion: true,
        child: ConsoleText(text, role: ConsoleTextRole.smallLabel),
      ),
    );
    final words = onTap == null
        ? lines
        : Material(
            type: MaterialType.transparency,
            child: InkWell(
              onTap: onTap,
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  minHeight: AppDesign.touchTarget,
                ),
                child: Align(
                  alignment: Alignment.centerLeft,
                  heightFactor: 1,
                  child: lines,
                ),
              ),
            ),
          );
    return ColoredBox(
      color: warning
          ? Color.alphaBlend(p.amber.withValues(alpha: .16), p.panel)
          : p.panel,
      child: Stack(
        alignment: Alignment.center,
        children: [
          LayoutBuilder(
            builder: (context, box) {
              // In the sidebar of a phone on its side.
              if (box.maxWidth < AppDesign.touchTarget * 5) {
                return Column(
                  children: [
                    Expanded(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: AppDesign.spaceXs,
                        ),
                        child: words,
                      ),
                    ),
                    action(true),
                  ],
                );
              }
              return Row(
                children: [
                  const SizedBox(width: AppDesign.spaceMd),
                  Expanded(
                    child: ConstrainedBox(
                      constraints: BoxConstraints(
                        maxHeight: MediaQuery.sizeOf(context).height * .2,
                      ),
                      child: words,
                    ),
                  ),
                  action(false),
                ],
              );
            },
          ),
          if (pending)
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: LinearProgressIndicator(minHeight: 2, value: value),
            ),
        ],
      ),
    );
  }
}
