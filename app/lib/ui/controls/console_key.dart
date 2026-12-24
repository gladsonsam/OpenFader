import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../text/console_fit_text.dart';
import '../text/console_shrink.dart';
import '../../palette.dart';
import '../layout/console_sections.dart';
import '../motion.dart';
import '../overlays/console_notice.dart';

/// Colour a [ConsoleKey] takes when it is on. An off key is always the matte
/// neutral body; tones never tint the off state.
enum ConsoleKeyTone {
  /// Default selected key, filled with the accent.
  neutral,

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

/// Resolved colours of one key state. [border] null means no hairline outline.
@immutable
class RubberKeySkin {
  final Color fill;
  final Color text;
  final Color? border;

  /// Of the [border], where it is more than a hairline.
  final double borderWidth;
  const RubberKeySkin({
    required this.fill,
    required this.text,
    this.border,
    this.borderWidth = AppDesign.keyHairline,
  });

  /// Matte off body.
  factory RubberKeySkin.off(
    ConsolePalette p, {
    Color? border,
    Color? text,
  }) => RubberKeySkin(
    fill: p.keyFill,
    text: text ?? p.text,
    border: border ?? p.keyBorder,
  );

  /// The body of an off key in the line of a selected thing.
  factory RubberKeySkin.outlined(ConsolePalette p) => RubberKeySkin(
    fill: p.keyFill,
    text: p.text,
    border: p.selectedLine,
    borderWidth: p.selectedWidth,
  );

  /// Solid on body of any [fill].
  factory RubberKeySkin.filled(
    ConsolePalette p,
    Color fill,
    Color text,
  ) => RubberKeySkin(
    fill: fill,
    text: text,
    border: p.keyEdge(fill),
  );

  factory RubberKeySkin.resolve(
    ConsolePalette p, {
    ConsoleKeyTone tone = ConsoleKeyTone.neutral,
    bool on = false,
  }) {
    if (!on) return RubberKeySkin.off(p);
    return switch (tone) {
      ConsoleKeyTone.neutral ||
      ConsoleKeyTone.accent => RubberKeySkin.filled(p, p.accentFill, p.onAccent),
      ConsoleKeyTone.danger ||
      ConsoleKeyTone.mute => RubberKeySkin.filled(p, p.mute, p.onDanger),
      ConsoleKeyTone.solo => RubberKeySkin.filled(p, p.solo, p.onSolo),
    };
  }

  RubberKeySkin disabled(ConsolePalette p) =>
      p.contrast
      // Hollow, as the colors of the two are too close to tell.
      ? RubberKeySkin(
          fill: p.background,
          text: p.disabledText,
          border: p.disabledText.withValues(alpha: .5),
        )
      : RubberKeySkin.off(p, text: p.disabledText);

  @override
  bool operator ==(Object other) =>
      other is RubberKeySkin &&
      other.fill == fill &&
      other.text == text &&
      other.border == border &&
      other.borderWidth == borderWidth;
  @override
  int get hashCode => Object.hash(
    fill,
    text,
    border,
    borderWidth,
  );
}

/// Paints the flat key body: a smooth fill, with a hairline when off.
class RubberKeyPainter extends CustomPainter {
  final RubberKeySkin skin;
  final BorderRadius radius;
  final bool pressed;

  /// Lightens dark fills, where a darker shade would not show.
  static Color pressedFill(Color fill) => Color.lerp(
    fill,
    fill.computeLuminance() < .05
        ? const Color(0xffffffff)
        : const Color(0xff000000),
    .15,
  )!;
  const RubberKeyPainter({
    required this.skin,
    this.radius = AppDesign.actionCorners,
    this.pressed = false,
  });

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) return;
    final body = radius.toRRect(Offset.zero & size);
    canvas.drawRRect(
      body,
      Paint()..color = pressed ? pressedFill(skin.fill) : skin.fill,
    );
    if (skin.border != null) {
      canvas.drawRRect(
        body.deflate(skin.borderWidth / 2),
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = skin.borderWidth
          ..color = skin.border!,
      );
    }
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
/// neutral; when [on], the key fills with [tone].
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

  /// Told on a tap, and to screen readers, while [onPressed] is null.
  final String? unavailableReason;

  /// Overrides the spoken name (defaults to [label]).
  final String? semanticLabel;

  /// Horizontal label padding; defaults to [AppDesign.spaceMd]. Narrow rails
  /// pass a smaller token so short labels keep their width.
  final double horizontalPadding;

  /// On-state fill override (for example a band colour); the label colour is
  /// derived from it. Off keys stay the neutral matte body.
  final Color? onColor;

  /// One of a few choices: [on] is an outline instead of a fill. A fill is for
  /// what can be heard, such as a mute.
  final bool outlined;

  /// Painted in place of the text label. [label] stays the spoken name.
  final Widget? glyph;

  /// One text size for this and its neighbours.
  final ConsoleSharedFit? fit;

  /// Stretches the painted body to the width its parent allows instead of
  /// wrapping its label.
  final bool expand;

  /// Fixed painted width; null sizes the key to its label.
  final double? width;

  /// Painted width inside [width], where neighbours share their touch areas.
  final double? bodyWidth;

  /// Label/icon colour overriding the tone's (for example a red Record label).
  final Color? foreground;

  /// Widget after the label, such as a drop-down arrow. With [width] set the
  /// label and trailing widget are spread to the key's ends.
  final Widget? trailing;

  /// Part of a [ConsoleSectionRow]: fills its place, without a body of its own.
  final bool section;
  const ConsoleKey({
    this.section = false,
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
    this.onColor,
    this.outlined = false,
    this.glyph,
    this.fit,
    this.expand = false,
    this.width,
    this.bodyWidth,
    this.foreground,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    var skin = on && outlined
        ? RubberKeySkin.outlined(p)
        : on && onColor != null
        ? RubberKeySkin.filled(p, onColor!, p.inkOn(onColor!))
        : RubberKeySkin.resolve(p, tone: tone, on: on);
    if (foreground != null) {
      skin = on
          ? RubberKeySkin(
              fill: skin.fill,
              text: foreground!,
              border: skin.border,
            )
          : RubberKeySkin.off(p, text: foreground);
    }
    final visual =
        height ?? (section ? ConsoleSectionRow.heightOf(context) : size.height);
    // The lines of its section already stand around it.
    if (section) {
      skin = on
          ? RubberKeySkin(fill: skin.fill, text: skin.text)
          : RubberKeySkin(
              // Beside a chosen key that has no color of its own.
              fill: outlined ? p.well : p.sectionKey,
              text: toggle ? p.mutedText : skin.text,
            );
    }
    final radius = section ? BorderRadius.zero : AppDesign.actionCorners;
    final name = semanticLabel ?? label;
    final reason = onPressed == null ? unavailableReason : null;
    return Semantics(
      button: true,
      container: true,
      excludeSemantics: true,
      enabled: onPressed != null,
      onTap: onPressed,
      toggled: toggle ? on : null,
      // A name can end with the reason itself.
      label: reason == null || name.endsWith(reason)
          ? name
          : '$name, $reason',
      child: ConsoleReasonTap(
        reason: reason,
        child: ConsolePressFeedback(
          enabled: onPressed != null && !section,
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
                      disabledForegroundColor: p.disabledText,
                      minimumSize: Size(
                        bodyWidth ??
                            width ??
                            (expand || section ? double.infinity : 0),
                        visual,
                      ),
                      maximumSize: Size(
                        bodyWidth ?? width ?? double.infinity,
                        visual,
                      ),
                      padding: EdgeInsets.symmetric(
                        horizontal: horizontalPadding,
                      ),
                      tapTargetSize: MaterialTapTargetSize.padded,
                      shape: RoundedRectangleBorder(borderRadius: radius),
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
                        disabledSkin: section
                            ? RubberKeySkin(
                                fill: p.rowSurface,
                                text: p.disabledText,
                              )
                            : on && outlined
                            // What was chosen stays to be seen.
                            ? RubberKeySkin(
                                fill: p.keyFill,
                                text: p.disabledText,
                                border: p.disabledText,
                                borderWidth: p.selectedWidth,
                              )
                            : skin.disabled(p),
                        radius: radius,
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
                                  switch (fit) {
                                    final fit? => ConsoleSharedText(
                                      label,
                                      fit,
                                    ),
                                    null => ConsoleShrink(child: Text(
                                    label,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                  )),
                                  },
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

/// A square key with only an icon at the end of a [ConsoleSectionRow].
class ConsoleIconKey extends StatelessWidget {
  final String label;
  final IconData icon;
  final VoidCallback? onPressed;
  final Color? foreground;
  final String? unavailableReason;

  /// Of its row, where that is not one touch target high.
  final double? height;
  const ConsoleIconKey({
    this.height,
    super.key,
    required this.label,
    required this.icon,
    required this.onPressed,
    this.foreground,
    this.unavailableReason,
  });

  @override
  Widget build(BuildContext context) => ConsoleKey(
    label: label,
    section: true,
    width: AppDesign.touchTarget + AppDesign.spaceSm,
    height: height,
    horizontalPadding: 0,
    foreground: foreground,
    onPressed: onPressed,
    unavailableReason: unavailableReason,
    glyph: Icon(icon, size: AppDesign.iconSize),
  );
}
