import 'package:material_ui/material_ui.dart';

import '../../palette.dart';
import '../design.dart';

class MusicianLabel extends StatelessWidget {
  final String text;
  final Color? color;
  final bool secondary;
  const MusicianLabel(this.text, {super.key, this.color, this.secondary = false});

  @override
  Widget build(BuildContext context) => SizedBox(
    height: secondary ? 16 : 20,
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
