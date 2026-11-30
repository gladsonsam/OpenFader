import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../motion.dart';

/// Colour a [ConsoleKey] takes when it is on. An off key is always the matte
/// neutral body; tones never tint the off state.
enum ConsoleKeyTone {
  /// Selected/pale key.
  neutral,

  /// Same as neutral; named for call sites that mean "selected".
  pale,

  /// Accent (lime by default). Green is the ON colour.
  accent,

  /// Danger red.
  danger,

  /// Mute (red).
  mute,

  /// Solo (amber).
  solo,
}

/// Painted body height of a [ConsoleKey]. The hit area stays at least
/// [AppDesign.touchTarget] tall around it.
enum ConsoleKeySize {
  compact(AppDesign.keyCompactHeight),
  regular(AppDesign.keyRegularHeight),

  /// Primary transport key (Record/Stop): taller body, larger label.
  hero(AppDesign.keyRegularHeight + AppDesign.spaceLg);

  final double height;
  const ConsoleKeySize(this.height);
}

/// Resolved colours of one rubber key state. [edge] null means no raised base
/// edge (the off state); [border] null means no hairline outline.
@immutable
class RubberKeySkin {
  final Color fill;
  final Color text;
  final Color? edge;
  final Color? border;
  final Color highlight;
  final Color grainLight, grainDark;
  final bool grain;
  const RubberKeySkin({
    required this.fill,
    required this.text,
    this.edge,
    this.border,
    required this.highlight,
    required this.grainLight,
    required this.grainDark,
    this.grain = true,
  });

  /// Matte off body.
  factory RubberKeySkin.off(
    ConsolePalette p, {
    Color? border,
    Color? text,
    bool grain = true,
  }) => RubberKeySkin(
    fill: p.keyFill,
    text: text ?? p.text,
    border: border ?? p.keyBorder,
    highlight: p.keyHighlight,
    grainLight: p.keyGrainLight,
    grainDark: p.keyGrainDark,
    grain: grain,
  );

  /// Solid on body of any [fill]; the base edge is a darker shade of it.
  factory RubberKeySkin.filled(
    ConsolePalette p,
    Color fill,
    Color text, {
    Color? edge,
  }) => RubberKeySkin(
    fill: fill,
    text: text,
    edge: edge ?? Color.lerp(fill, p.keyEdgeShade, .4),
    highlight: p.keyHighlight,
    grainLight: p.keyGrainLight,
    grainDark: p.keyGrainDark,
  );

  factory RubberKeySkin.resolve(
    ConsolePalette p, {
    ConsoleKeyTone tone = ConsoleKeyTone.neutral,
    bool on = false,
  }) {
    if (!on) return RubberKeySkin.off(p);
    return switch (tone) {
      ConsoleKeyTone.neutral || ConsoleKeyTone.pale => RubberKeySkin.filled(
        p,
        p.keyPale,
        p.onKeyPale,
        edge: p.keyPaleEdge,
      ),
      ConsoleKeyTone.accent => RubberKeySkin.filled(p, p.accent, p.onAccent),
      ConsoleKeyTone.danger ||
      ConsoleKeyTone.mute => RubberKeySkin.filled(p, p.mute, p.onDanger),
      ConsoleKeyTone.solo => RubberKeySkin.filled(p, p.solo, p.onSolo),
    };
  }

  RubberKeySkin disabled(ConsolePalette p) =>
      RubberKeySkin.off(p, text: p.mutedText, grain: false);

  @override
  bool operator ==(Object other) =>
      other is RubberKeySkin &&
      other.fill == fill &&
      other.text == text &&
      other.edge == edge &&
      other.border == border &&
      other.highlight == highlight &&
      other.grainLight == grainLight &&
      other.grainDark == grainDark &&
      other.grain == grain;
  @override
  int get hashCode => Object.hash(
    fill,
    text,
    edge,
    border,
    highlight,
    grainLight,
    grainDark,
    grain,
  );
}

/// Deterministic noise offsets for one grain tile, built once.
final Float32List _grainA = _noise(11, 70);
final Float32List _grainB = _noise(29, 70);
Float32List _noise(int seed, int count) {
  var s = seed;
  final out = Float32List(count * 2);
  for (var i = 0; i < out.length; i++) {
    s = (s * 1103515245 + 12345) & 0x7fffffff;
    out[i] = (s % 4800) / 100;
  }
  return out;
}

/// Paints the rubber body: matte grain with hairline when off; a solid fill
/// over a darker base-edge band with a light top highlight when on.
class RubberKeyPainter extends CustomPainter {
  final RubberKeySkin skin;
  final BorderRadius radius;
  final bool pressed;
  const RubberKeyPainter({
    required this.skin,
    this.radius = AppDesign.actionCorners,
    this.pressed = false,
  });

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) return;
    final body = radius.toRRect(Offset.zero & size);
    final raised = skin.edge != null;
    final band = math.min(AppDesign.keyEdgeBand, size.height / 4);
    final face = raised
        ? radius.toRRect(Rect.fromLTWH(0, 0, size.width, size.height - band))
        : body;
    var fill = skin.fill;
    if (pressed) fill = Color.lerp(fill, const Color(0xff000000), .12)!;
    canvas.save();
    canvas.clipRRect(body);
    if (raised) canvas.drawRRect(body, Paint()..color = skin.edge!);
    canvas.drawRRect(face, Paint()..color = fill);
    if (skin.grain) _grain(canvas, face.outerRect);
    if (raised) {
      final r = radius.topLeft.x;
      canvas.drawLine(
        Offset(r, AppDesign.keyHairline / 2),
        Offset(size.width - r, AppDesign.keyHairline / 2),
        Paint()
          ..color = skin.highlight
          ..strokeWidth = AppDesign.keyHairline,
      );
    }
    canvas.restore();
    if (skin.border != null) {
      canvas.drawRRect(
        body.deflate(AppDesign.keyHairline / 2),
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = AppDesign.keyHairline
          ..color = skin.border!,
      );
    }
  }

  void _grain(Canvas canvas, Rect r) {
    final light = Paint()
      ..color = skin.grainLight
      ..strokeWidth = 1;
    final dark = Paint()
      ..color = skin.grainDark
      ..strokeWidth = 1;
    const t = AppDesign.keyGrainTile;
    canvas.save();
    canvas.clipRect(r);
    for (var y = r.top; y < r.bottom; y += t) {
      for (var x = r.left; x < r.right; x += t) {
        canvas.save();
        canvas.translate(x, y);
        canvas.drawRawPoints(ui.PointMode.points, _grainA, light);
        canvas.drawRawPoints(ui.PointMode.points, _grainB, dark);
        canvas.restore();
      }
    }
    canvas.restore();
  }

  @override
  bool shouldRepaint(RubberKeyPainter o) =>
      o.skin != skin || o.radius != radius || o.pressed != pressed;
}

/// `ButtonStyle.backgroundBuilder` that paints [skin] (or [disabledSkin] when
/// the button is disabled). Use with `TextButton`; pair with a transparent
/// `backgroundColor` and `foregroundColor: skin.text`.
Widget Function(BuildContext, Set<WidgetState>, Widget?) rubberBackground(
  RubberKeySkin skin, {
  RubberKeySkin? disabledSkin,
  BorderRadius radius = AppDesign.actionCorners,
}) =>
    (context, states, child) => CustomPaint(
      painter: RubberKeyPainter(
        skin: states.contains(WidgetState.disabled) && disabledSkin != null
            ? disabledSkin
            : skin,
        radius: radius,
        pressed: states.contains(WidgetState.pressed),
      ),
      child: child,
    );

/// Rubber key: a momentary or toggle action with a matte body. Off keys are
/// neutral; when [on], the key fills with [tone] and shows a darker base edge.
/// Painted height is [size] (or [height]); the hit area is at least
/// [AppDesign.touchTarget]. Labels are sentence case.
class ConsoleKey extends StatelessWidget {
  final String label;
  final VoidCallback? onPressed;
  final bool on;

  /// Exposes toggle semantics (state = [on]) instead of plain button.
  final bool toggle;
  final ConsoleKeyTone tone;
  final ConsoleKeySize size;

  /// Overrides [size]'s painted height.
  final double? height;
  final IconData? icon;

  /// Shown as tooltip and semantic hint while [onPressed] is null.
  final String? unavailableReason;

  /// Overrides the spoken name (defaults to [label]).
  final String? semanticLabel;

  /// Horizontal label padding; defaults to [AppDesign.spaceMd]. Narrow rails
  /// pass a smaller token so short labels keep their width.
  final double horizontalPadding;

  /// Stretch the painted body to the width it is given.
  final bool fillWidth;

  /// On-state fill override (for example a band colour); the label colour is
  /// derived from it. Off keys stay the neutral matte body.
  final Color? onColor;

  /// Painted in place of the text label. [label] stays the spoken name.
  final Widget? glyph;

  /// Fills the width its parent allows instead of wrapping its label.
  final bool expand;

  /// Fixed painted width; null sizes the key to its label.
  final double? width;

  /// Label/icon colour overriding the tone's (for example a red Record label).
  final Color? foreground;

  /// Widget after the label, such as a drop-down arrow. With [width] set the
  /// label and trailing widget are spread to the key's ends.
  final Widget? trailing;
  const ConsoleKey({
    super.key,
    required this.label,
    required this.onPressed,
    this.on = false,
    this.toggle = false,
    this.tone = ConsoleKeyTone.neutral,
    this.size = ConsoleKeySize.regular,
    this.height,
    this.icon,
    this.unavailableReason,
    this.semanticLabel,
    this.horizontalPadding = AppDesign.spaceMd,
    this.fillWidth = false,
    this.onColor,
    this.glyph,
    this.expand = false,
    this.width,
    this.foreground,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    var skin = on && onColor != null
        ? RubberKeySkin.filled(p, onColor!, p.inkOn(onColor!))
        : RubberKeySkin.resolve(p, tone: tone, on: on);
    if (foreground != null) {
      skin = on
          ? RubberKeySkin(
              fill: skin.fill,
              text: foreground!,
              edge: skin.edge,
              border: skin.border,
              highlight: skin.highlight,
              grainLight: skin.grainLight,
              grainDark: skin.grainDark,
              grain: skin.grain,
            )
          : RubberKeySkin.off(p, text: foreground);
    }
    final visual = height ?? size.height;
    final name = semanticLabel ?? label;
    final reason = onPressed == null ? unavailableReason : null;
    return Semantics(
      button: true,
      container: true,
      excludeSemantics: true,
      enabled: onPressed != null,
      onTap: onPressed,
      toggled: toggle ? on : null,
      label: reason == null ? name : '$name, $reason',
      child: Tooltip(
        message: reason ?? '',
        child: ConsolePressFeedback(
          enabled: onPressed != null,
          child: SizedBox(
            width: width,
            height: math.max(AppDesign.touchTarget, visual),
            child: Center(
              widthFactor: width == null ? 1 : null,
              child: TextButton(
                onPressed: onPressed,
                style:
                    TextButton.styleFrom(
                      backgroundColor: Colors.transparent,
                      foregroundColor: skin.text,
                      disabledForegroundColor: p.mutedText,
                      minimumSize: Size(
                        width ?? (fillWidth || expand ? double.infinity : 0),
                        visual,
                      ),
                      maximumSize: Size(width ?? double.infinity, visual),
                      padding: EdgeInsets.symmetric(
                        horizontal: horizontalPadding,
                      ),
                      tapTargetSize: MaterialTapTargetSize.padded,
                      shape: const RoundedRectangleBorder(
                        borderRadius: AppDesign.actionCorners,
                      ),
                      textStyle: AppDesign.type(
                        size == ConsoleKeySize.hero
                            ? AppDesign.entryValue
                            : AppDesign.controlLabel,
                        weight: FontWeight.w600,
                      ),
                    ).copyWith(
                      animationDuration: MediaQuery.disableAnimationsOf(context)
                          ? Duration.zero
                          : ConsoleMotion.state,
                      backgroundBuilder: rubberBackground(
                        skin,
                        disabledSkin: skin.disabled(p),
                      ),
                    ),
                child: ExcludeSemantics(
                  child: Row(
                    mainAxisSize: width == null
                        ? MainAxisSize.min
                        : MainAxisSize.max,
                    mainAxisAlignment: trailing == null
                        ? MainAxisAlignment.center
                        : MainAxisAlignment.spaceBetween,
                    children: [
                      Flexible(
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (icon != null) ...[
                              Icon(icon, size: AppDesign.removeIconSize),
                              const SizedBox(width: AppDesign.spaceSm),
                            ],
                            Flexible(
                              child:
                                  glyph ??
                                  Text(
                                    label,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                  ),
                            ),
                          ],
                        ),
                      ),
                      if (trailing != null) ...[
                        const SizedBox(width: AppDesign.spaceSm),
                        trailing!,
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
