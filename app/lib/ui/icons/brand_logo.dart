import 'package:material_ui/material_ui.dart';

/// The logo, from its approved picture. As a drawing it has some 150 shapes,
/// which a phone would draw again in every frame.
class BrandLogo extends StatelessWidget {
  final double size;
  final String? semanticsLabel;
  const BrandLogo({super.key, required this.size, this.semanticsLabel});

  @override
  Widget build(BuildContext context) => Image.asset(
        'assets/brand/open-fader-logo-256.png',
        width: size,
        height: size,
        filterQuality: FilterQuality.medium,
        semanticLabel: semanticsLabel,
        excludeFromSemantics: semanticsLabel == null,
      );
}
