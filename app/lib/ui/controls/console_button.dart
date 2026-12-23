import 'package:material_ui/material_ui.dart';

import '../../palette.dart';
import '../../design.dart';
import '../text/console_shrink.dart';
import '../motion.dart';
import 'console_key.dart';

/// Emphasis and intent of a [ConsoleButton].
enum ConsoleButtonVariant {
  /// Default action on a control background.
  secondary,

  /// The single main action of a view or dialog, filled with the accent.
  primary,

  /// Low-emphasis action with no background, such as Cancel in dense spots.
  quiet,

  /// Risky action that is not the main one, outlined in the danger colour.
  danger,

  /// Confirms an irreversible action, filled with the danger colour.
  destructive,
}

/// Horizontal padding of a [ConsoleButton].
enum ConsoleButtonPadding {
  /// The density's [ConsoleButtonSize.horizontalPadding].
  standard,

  /// Horizontal [AppDesign.spaceSm] only.
  tight,

  /// None; for fixed-width slots inside an already-sized parent.
  none,
}

/// Density of a [ConsoleButton]: label size, painted body height and body
/// padding. The interactive target stays at least [AppDesign.touchTarget]
/// tall, independent of the painted body.
enum ConsoleButtonSize {
  /// Smallest label, for dense inline actions.
  dense(AppDesign.minorText, AppDesign.actionDenseHeight, AppDesign.spaceSm),

  /// Dense toolbars and inline actions.
  compact(
      AppDesign.smallLabel, AppDesign.actionCompactHeight, AppDesign.spaceSm),

  /// Dialog actions and standard form buttons.
  regular(AppDesign.controlLabel, AppDesign.actionRegularHeight,
      AppDesign.spaceMd),

  /// Prominent page-level actions.
  large(AppDesign.rowLabel, AppDesign.actionLargeHeight, AppDesign.spaceMd),

  /// Front-door actions with a large glyph.
  hero(AppDesign.entryValue, AppDesign.actionHeroHeight, AppDesign.spaceMd);

  final double fontSize;

  /// Painted height of the button body. Padding outside it keeps the
  /// interactive target at least [AppDesign.touchTarget] tall.
  final double bodyHeight;

  /// Horizontal padding inside the painted body.
  final double horizontalPadding;
  const ConsoleButtonSize(
      this.fontSize, this.bodyHeight, this.horizontalPadding);
}

/// Shared console action: quiet hover/press feedback, keyboard focus, and a
/// target of at least 44 points around a smaller painted body. Colour indicates
/// state or intent rather than screen type.
class ConsoleButton extends StatelessWidget {
  final String label;
  final VoidCallback? onPressed;
  final ConsoleButtonVariant variant;
  final ConsoleButtonSize size;
  final bool selected;
  final Color? accent;
  final IconData? icon;

  /// On-colour used when the button is filled; defaults to the palette's.
  final Color? foreground;

  /// Custom widget before the label (alternative to [icon]).
  final Widget? leading;

  /// Widget after the label, such as a drop-down arrow.
  final Widget? trailing;
  final ConsoleButtonPadding padding;
  final MainAxisAlignment alignment;

  /// Below 1 for a label that is not confirmed yet.
  final double labelOpacity;

  /// Optional muted second line under the label.
  final String? subtitle;
  const ConsoleButton({
    super.key,
    required this.label,
    required this.onPressed,
    this.variant = ConsoleButtonVariant.secondary,
    this.size = ConsoleButtonSize.compact,
    this.selected = false,
    this.accent,
    this.icon,
    this.foreground,
    this.leading,
    this.trailing,
    this.padding = ConsoleButtonPadding.standard,
    this.alignment = MainAxisAlignment.center,
    this.subtitle,
    this.labelOpacity = 1,
  }) : assert(icon == null || leading == null);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final danger =
        variant == ConsoleButtonVariant.danger ||
        variant == ConsoleButtonVariant.destructive;
    final quiet =
        variant == ConsoleButtonVariant.quiet && !(selected && p.quietFills);
    final active = danger ? p.readable(p.mute) : accent ?? p.accent;
    // A quiet button paints no fill, so its text color shows the selection.
    final filled =
        selected && !quiet ||
        variant == ConsoleButtonVariant.primary ||
        variant == ConsoleButtonVariant.destructive;
    final outlined = variant == ConsoleButtonVariant.danger && !filled;
    // The accent is ink on a light page, where a fill keeps its own colour.
    final own = accent == p.accent ? null : accent;
    final fill = danger ? p.mute : own ?? p.accentFill;
    final textColor = filled
        ? (foreground ?? (danger
              ? p.onDanger
              : own == null
              ? p.onAccent
              : p.onFill(fill)))
        : quiet && (selected || accent != null)
        ? active
        : p.text;
    final animationsOff = MediaQuery.disableAnimationsOf(context);
    final skin = filled
        ? RubberKeySkin.filled(p, fill, textColor)
        : RubberKeySkin.off(p, border: outlined ? active : null);
    return ConsolePressFeedback(
      enabled: onPressed != null,
      child: TextButton(
        onPressed: onPressed,
        style:
            TextButton.styleFrom(
              backgroundColor: Colors.transparent,
              foregroundColor: textColor,
              disabledBackgroundColor: Colors.transparent,
              disabledForegroundColor: p.mutedText,
              minimumSize: Size(0, size.bodyHeight),
              alignment: switch (alignment) {
                MainAxisAlignment.start => Alignment.centerLeft,
                MainAxisAlignment.end => Alignment.centerRight,
                _ => Alignment.center,
              },
              padding: switch (padding) {
                ConsoleButtonPadding.standard => EdgeInsets.symmetric(
                    horizontal: size.horizontalPadding,
                    vertical: AppDesign.spaceXs),
                ConsoleButtonPadding.tight => const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceSm,
                    vertical: AppDesign.spaceXs),
                ConsoleButtonPadding.none => EdgeInsets.zero,
              },
              textStyle: AppDesign.type(size.fontSize, weight: FontWeight.w600),
              shape: const RoundedRectangleBorder(
                borderRadius: AppDesign.actionCorners,
              ),
              // The painted body is smaller than the target. Padded keeps the
              // Material target around the compact body; the enclosing layout
              // may clamp it to the 44-point minimum.
              tapTargetSize: MaterialTapTargetSize.padded,
              side: outlined ? BorderSide(color: active) : BorderSide.none,
            ).copyWith(
              backgroundBuilder: quiet
                  ? null
                  : rubberBackground(skin, disabledSkin: skin.disabled(p)),
              animationDuration: animationsOff
                  ? Duration.zero
                  : ConsoleMotion.state,
              side: WidgetStateProperty.resolveWith(
                (states) => states.contains(WidgetState.focused)
                    ? BorderSide(color: p.selectedLine, width: p.focusWidth)
                    : outlined
                    ? BorderSide(color: active)
                    : BorderSide.none,
              ),
            ),
        child: Semantics(
          selected: selected ? true : null,
          child: Row(
          mainAxisSize: alignment == MainAxisAlignment.spaceBetween
              ? MainAxisSize.max
              : MainAxisSize.min,
          mainAxisAlignment: alignment,
          children: [
            if (leading != null) ...[
              leading!,
              const SizedBox(width: AppDesign.spaceSm),
            ] else if (icon != null) ...[
              Icon(icon, size: AppDesign.iconSize),
              const SizedBox(width: AppDesign.spaceSm),
            ],
            Flexible(
              child: subtitle == null
                  ? Opacity(
                      opacity: labelOpacity,
                      child: ConsoleShrink(
                        child: Text(
                          label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: alignment == MainAxisAlignment.start
                              ? TextAlign.start
                              : TextAlign.center,
                        ),
                      ),
                    )
                  : Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: alignment == MainAxisAlignment.start
                          ? CrossAxisAlignment.start
                          : CrossAxisAlignment.center,
                      children: [
                        ConsoleShrink(child: Text(label, maxLines: 1, overflow: TextOverflow.ellipsis)),
                        ConsoleShrink(child: Text(
                          subtitle!,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: AppDesign.type(
                            AppDesign.minorText,
                            color: filled ? textColor : p.mutedText,
                            weight: FontWeight.w400,
                          ),
                        )),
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
    );
  }
}
