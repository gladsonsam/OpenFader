import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controller.dart';
import '../design.dart';
import '../page_layout.dart';
import 'hold_to_edit.dart';
import 'nameplate.dart' show StripNames;

/// The names of a piece with a fader. Holding them opens the layout editor.
class PieceHead extends StatelessWidget {
  final MixerController controller;
  final PagePiece tile;
  final List<Widget> children;
  const PieceHead(
    this.controller,
    this.tile, {
    super.key,
    required this.children,
  });

  @override
  Widget build(BuildContext context) => HoldToEdit(
    controller: controller,
    onEdit: () => controller.edit.beginAtPiece(tile),
    child: ColoredBox(
      color: ConsolePalette.of(context).panel,
      child: Column(children: children),
    ),
  );
}

class PieceLabel extends StatelessWidget {
  final String text;
  final Color? color;
  final bool secondary;
  const PieceLabel(this.text, {super.key, this.color, this.secondary = false});

  @override
  Widget build(BuildContext context) => Container(
    height: secondary ? 16 : 20,
    padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
    child: LayoutBuilder(
      builder: (context, box) => FittedBox(
        fit: BoxFit.scaleDown,
        // Keep the identifying suffix on short names on a narrow phone
        // strip. Bound the shrink so long custom names still ellipsize.
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: box.maxWidth * (secondary ? 1.12 : 1.32)),
          child: Text(
            text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
            style: mixerType(
              context,
              secondary ? 12 : 15,
              weight: secondary ? FontWeight.w500 : FontWeight.w700,
              color:
                  color ??
                  (secondary ? ConsolePalette.of(context).mutedText : ConsolePalette.of(context).text),
            ),
          ),
        ),
      ),
    ),
  );
}

/// The name of a channel, in the size of the other names on the page.
class PieceName extends StatelessWidget {
  final String text;
  final Color? color;
  const PieceName(this.text, {super.key, this.color});

  @override
  Widget build(BuildContext context) {
    final names = StripNames.of(context);
    if (names == null) return PieceLabel(text, color: color);
    final style = mixerType(
      context,
      AppDesign.controlLabel,
      weight: FontWeight.w600,
      color: color ?? ConsolePalette.of(context).text,
    );
    return SizedBox(
      height: AppDesign.spaceXl,
      child: LayoutBuilder(
        builder: (context, box) => Center(
          child: Text(
            text,
            maxLines: 1,
            softWrap: false,
            overflow: TextOverflow.ellipsis,
            style: style.copyWith(
              // Never higher than its line, whatever the text size.
              fontSize: math.min(
                names.size(context, style, box.maxWidth),
                AppDesign.controlLabel /
                    math.max(
                      1,
                      MediaQuery.textScalerOf(context).scale(
                            AppDesign.controlLabel * 1.25,
                          ) /
                          AppDesign.spaceXl,
                    ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// In the place of a level that is not read yet.
class LevelLoading extends StatelessWidget {
  const LevelLoading({super.key});

  @override
  Widget build(BuildContext context) => const Center(
    child: SizedBox.square(
      dimension: AppDesign.iconSize,
      child: CircularProgressIndicator(
        strokeWidth: 2,
        semanticsLabel: 'Loading level',
      ),
    ),
  );
}
