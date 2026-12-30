import 'package:material_ui/material_ui.dart';

/// Shared application UI tokens. Prefer named roles over page-local literals.
/// Reusable controls live in ui/console.dart.
/// Runtime colors live in ConsolePalette and are resolved from the widget tree.
abstract final class AppDesign {
  static const radius = BorderRadius.all(Radius.circular(panelRadius));
  static const cornerRadius = Radius.circular(panelRadius);
  static const font = 'Barlow';

  // One immutable scale for application chrome and forms. Keep graph geometry
  // and protocol/fader calculations in their owning modules.
  static const spaceXs = 4.0;
  static const spaceSm = 8.0;
  static const spaceMd = 12.0;
  static const spaceLg = 16.0;
  static const spaceXl = 24.0;
  static const space2xl = 32.0;
  static const pagePadding = EdgeInsets.all(spaceLg);
  static const panelPadding = EdgeInsets.all(spaceMd);
  static const controlPadding = EdgeInsets.symmetric(
    horizontal: spaceMd,
    vertical: 10,
  );
  static const fieldPadding = EdgeInsets.all(spaceMd);

  static const touchTarget = 44.0;
  static const controlHeight = 48.0;

  /// Empty space a key of one [touchTarget] has around its icon.
  static const keyAir = (touchTarget - iconSize) / 2;

  /// Page navigation accepts a deliberate drag or a shorter, quick flick.
  static const pageSwipeDistance = touchTarget;
  static const pageFlingDistance = spaceXl;
  static const pageFlingVelocity = 450.0;

  /// Draggable graph node (EQ band, gate/compressor handle). One size for every
  /// graph, held or not.
  static const graphNodeRadius = 22.0;
  static const graphNodeRadiusCompact = 15.0;
  static const graphNodeFocusGap = 8.0;
  static const graphNodeFocusStroke = 2.0;
  static const graphNodeRingStroke = 2.0;
  static const graphNodeRingStrokeFocused = 3.0;
  static const graphNodeLabel = 14.0;

  /// Pointer capture radius: covers the held node and the minimum target.
  static const graphNodeHitRadius = 30.0;

  // Action bodies are painted smaller than their interactive target. The target
  // stays at least [touchTarget]; each density only changes the painted body.
  static const actionDenseHeight = 28.0;
  static const actionCompactHeight = 30.0;
  static const actionRegularHeight = 34.0;
  static const actionLargeHeight = 38.0;
  static const actionHeroHeight = controlHeight;

  /// Mute and Solo as a section of the fader panel. Taps count around it too.
  static const sectionKeyHeight = 36.0;
  static const actionRadius = 8.0;

  /// Rubber key: visual heights, base-edge band and hairline.
  static const keyCompactHeight = 32.0;
  static const keyRegularHeight = 40.0;
  static const keyEdgeBand = 3.0;
  static const keyHairline = 1.0;

  /// Name column of an inline slider row (send name, then track, then key).
  static const inlineLabelWidth = 96.0;

  /// Smallest slider track an inline row may keep before the grid drops a column.
  static const inlineTrackMin = 160.0;

  /// Value-range bar at the foot of a value tile.
  static const valueBarHeight = 4.0;

  /// The last known mixer behind a note, clearly not in use.
  static const lastKnownOpacity = 0.5;
  static const actionCorners = BorderRadius.all(Radius.circular(actionRadius));
  static const actionPadding = EdgeInsets.symmetric(
    horizontal: spaceMd,
    vertical: spaceXs,
  );
  static const settingsRowHeight = 68.0;
  static const compactSettingsRowHeight = 64.0;
  static const controlSize = Size(touchTarget, touchTarget);
  static const iconSize = 22.0;
  static const removeIconSize = 16.0;
  static const toggleWidth = 60.0;
  static const compactToggleWidth = 50.0;
  static const controlBarMinHeight = touchTarget + 2 * spaceSm;
  static const toolbarVerticalPadding = spaceXs;

  static const toolbarCompactHeight = 56.0;
  static const toolbarHeight = 60.0;
  static const readoutHeight = 52.0;
  static const panelRadius = 10.0;
  static const fieldRadius = 8.0;

  static const microText = 10.0;

  /// Painter tick labels only; not for widgets.
  static const tickLabel = 8.0;
  static const minorText = 11.0;
  static const caption = 12.0;
  static const smallLabel = 13.0;
  static const body = 14.0;
  static const controlLabel = 16.0;
  static const rowLabel = 17.0;
  static const sectionTitle = 18.0;
  static const pageTitle = 26.0;
  static const dialogTitle = 20.0;
  static const sheetTitle = 22.0;
  static const entryValue = 24.0;
  static const dialogMaxWidth = 520.0;

  /// Of a panel with a list that has pictures beside the names.
  static const widePanelMaxWidth = 680.0;
  static const parameterValue = 18.0;
  static const compactParameterValue = 16.0;

  /// Narrow content panes (not the whole window).
  static const narrowBreakpoint = 600.0;
  static const phoneBreakpoint = 700.0;
  static const mixerRailBreakpoint = 600.0;
  static const compactToolbarBreakpoint = 800.0;

  /// Below this height the faders need every row they can get.
  static const shortHeight = 480.0;

  /// From here a strip has room for a larger icon and name.
  static const tallHeight = 1000.0;

  /// From here all strips of most mixers fit with some width to spare.
  static const largeWindowWidth = 2000.0;

  /// A phone on its side: short, but wide enough for the sidebar.
  static bool landscapePhone(Size size) =>
      size.height < shortHeight && size.width >= narrowBreakpoint;
  static const settingsSidebarBreakpoint = 900.0;

  /// From here two columns stand beside each other, also on an upright tablet.
  static const twoColumnBreakpoint = 744.0;
  static const menuConstraints = BoxConstraints(
    minWidth: 224,
    maxWidth: 320,
    maxHeight: 400,
  );
  static const selectMenuConstraints = BoxConstraints(
    minWidth: 180,
    maxWidth: 320,
    maxHeight: 400,
  );
  static const selectMaxWidth = 260.0;
  static const compactSelectMaxWidth = 174.0;
  static const feedbackDuration = Duration(milliseconds: 40);

  /// Puts the capitals of our font in the middle of their line, so a label
  /// stands level with the icon beside it.
  static const lineHeight = 1.05;

  /// The whole height of our font, for one line with accents or in another
  /// script. A text that is cut off is also cut at its [lineHeight].
  static const fullHeight = 1.2;

  /// For text that runs over more lines.
  static const textHeight = 1.15;

  /// The usual text of the app: our font on one line.
  static TextStyle type(
    double size, {
    Color? color,
    FontWeight weight = FontWeight.w400,
    double height = lineHeight,
  }) => text(
    family: font,
    height: height,
    size: size,
    color: color,
    weight: weight,
  );

  /// Every text size and weight passes here. What is left out comes from the
  /// text around it.
  static TextStyle text({
    double? size,
    FontWeight? weight,
    Color? color,
    double? height,
    String? family,
    List<FontFeature>? features,
  }) => TextStyle(
    fontFamily: family,
    height: height,
    fontSize: size,
    color: color,
    fontWeight: weight,
    fontFeatures: features,
  );
}
