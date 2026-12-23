import 'package:material_ui/material_ui.dart';
import 'design.dart';
import 'palette.dart';
import 'ui/density.dart';

/// One theme for the mixer, detail pages, dialogs, menus and startup screen.
ThemeData u4Theme({
  Brightness brightness = Brightness.dark,
  String accent = 'lime',
  bool contrast = false,
  bool largeTargets = true,
}) {
  final p = ConsolePalette(
    brightness: brightness,
    accentName: accent,
    contrast: contrast,
  );
  final scheme = ColorScheme(
    brightness: brightness,
    surface: p.page,
    surfaceContainer: p.panel,
    surfaceContainerHighest: p.control,
    primary: p.accentFill,
    onPrimary: p.onAccent,
    secondary: p.accentFill,
    onSecondary: p.onAccent,
    error: p.readable(p.meterRed),
    onError: p.onDanger,
    onSurface: p.text,
    onSurfaceVariant: p.mutedText,
    outline: p.lineCtl,
    outlineVariant: p.linePanel,
  );
  final theme = ThemeData(
    useMaterial3: true,
    brightness: brightness,
    extensions: [p, ConsoleDensity(largeTargets: largeTargets)],
    colorScheme: scheme,
    scaffoldBackgroundColor: p.page,
    canvasColor: p.page,
    cardColor: p.panel,
    dividerColor: p.divider,
    fontFamily: AppDesign.font,
    splashFactory: NoSplash.splashFactory,
  );
  final shape = RoundedRectangleBorder(borderRadius: AppDesign.radius);
  final actionShape =
      RoundedRectangleBorder(borderRadius: AppDesign.actionCorners);
  return theme.copyWith(
    textTheme: theme.textTheme
        .apply(bodyColor: p.text, displayColor: p.text)
        .copyWith(
            bodyMedium: AppDesign.type(AppDesign.body,
                color: p.text, height: AppDesign.textHeight),
            bodySmall: AppDesign.type(AppDesign.caption,
                color: p.text, height: AppDesign.textHeight),
            bodyLarge: AppDesign.type(AppDesign.controlLabel, color: p.text),
            titleSmall: AppDesign.type(AppDesign.controlLabel,
                color: p.text, weight: FontWeight.w600)),
    // Painted action bodies stay smaller than their interactive targets.
    // Compact page density must not shrink the target below 44 points.
    textButtonTheme: TextButtonThemeData(
        style: TextButton.styleFrom(
      animationDuration: AppDesign.feedbackDuration,
      foregroundColor: p.text,
      backgroundColor: p.control,
      minimumSize: const Size(0, AppDesign.actionRegularHeight),
      padding: AppDesign.actionPadding,
      visualDensity: VisualDensity.standard,
      tapTargetSize: MaterialTapTargetSize.padded,
      shape: actionShape,
      textStyle: AppDesign.type(AppDesign.body, weight: FontWeight.w600),
    ).copyWith(
            overlayColor: WidgetStateProperty.resolveWith(
                (states) => states.contains(WidgetState.pressed)
                    ? p.text.withValues(alpha: .16)
                    : states.contains(WidgetState.hovered)
                        ? p.text.withValues(alpha: .06)
                        : null))),
    outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
      animationDuration: AppDesign.feedbackDuration,
      foregroundColor: p.accent,
      minimumSize: const Size(0, AppDesign.actionRegularHeight),
      padding: AppDesign.actionPadding,
      visualDensity: VisualDensity.standard,
      tapTargetSize: MaterialTapTargetSize.padded,
      textStyle: AppDesign.type(AppDesign.body, weight: FontWeight.w600),
      side: BorderSide(color: p.lineCtl),
      shape: actionShape,
    )),
    filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
      animationDuration: AppDesign.feedbackDuration,
      foregroundColor: p.onAccent,
      backgroundColor: p.accentFill,
      minimumSize: const Size(0, AppDesign.actionRegularHeight),
      padding: AppDesign.actionPadding,
      visualDensity: VisualDensity.standard,
      tapTargetSize: MaterialTapTargetSize.padded,
      textStyle: AppDesign.type(AppDesign.body, weight: FontWeight.w600),
      shape: actionShape,
    )),
    elevatedButtonTheme: ElevatedButtonThemeData(
        style: ElevatedButton.styleFrom(
      animationDuration: AppDesign.feedbackDuration,
      minimumSize: const Size(0, AppDesign.actionRegularHeight),
      padding: AppDesign.actionPadding,
      visualDensity: VisualDensity.standard,
      tapTargetSize: MaterialTapTargetSize.padded,
      textStyle: AppDesign.type(AppDesign.body, weight: FontWeight.w600),
      shape: actionShape,
    )),
    iconButtonTheme: IconButtonThemeData(
        style: IconButton.styleFrom(
      animationDuration: AppDesign.feedbackDuration,
      foregroundColor: p.mutedText,
      iconSize: AppDesign.iconSize,
      minimumSize: AppDesign.controlSize,
      visualDensity: VisualDensity.standard,
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      shape: actionShape,
    )),
    inputDecorationTheme: InputDecorationThemeData(
      filled: true,
      fillColor: p.well,
      labelStyle: TextStyle(color: p.mutedText),
      hintStyle: TextStyle(color: p.textSubtle),
      contentPadding: AppDesign.fieldPadding,
      prefixIconConstraints:
          const BoxConstraints(minHeight: AppDesign.touchTarget),
      border: OutlineInputBorder(
          borderRadius: AppDesign.radius, borderSide: BorderSide(color: p.lineCtl)),
      enabledBorder: OutlineInputBorder(
          borderRadius: AppDesign.radius, borderSide: BorderSide(color: p.lineCtl)),
      focusedBorder: OutlineInputBorder(
          borderRadius: AppDesign.radius, borderSide: BorderSide(color: p.accent)),
    ),
    // The arrow of an open part, which would be bright on grey.
    expansionTileTheme: ExpansionTileThemeData(iconColor: p.accent),
    progressIndicatorTheme: ProgressIndicatorThemeData(color: p.accent),
    textSelectionTheme: TextSelectionThemeData(cursorColor: p.accent),
    switchTheme: SwitchThemeData(
        trackOutlineColor: WidgetStatePropertyAll(p.switchEdge)),
    popupMenuTheme: PopupMenuThemeData(
        color: p.menu,
        surfaceTintColor: Colors.transparent,
        shape: shape,
        textStyle: AppDesign.type(15)),
    dialogTheme: DialogThemeData(
        backgroundColor: p.panel,
        surfaceTintColor: Colors.transparent,
        shape: shape),
    bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: p.page, surfaceTintColor: Colors.transparent),
    tooltipTheme: TooltipThemeData(
        decoration: BoxDecoration(color: p.control, borderRadius: AppDesign.radius),
        textStyle: AppDesign.type(12, height: AppDesign.textHeight)),
    sliderTheme: theme.sliderTheme.copyWith(
        // A touch on the track never jumps to that value.
        allowedInteraction: SliderInteraction.slideOnly,
        activeTrackColor: p.accent,
        thumbColor: p.text,
        inactiveTrackColor: p.control,
        overlayColor: p.accent.withValues(alpha: .08)),
    scrollbarTheme: const ScrollbarThemeData(
        thumbVisibility: WidgetStatePropertyAll(false)),
  );
}
