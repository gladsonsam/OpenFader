import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../custom_buttons.dart';
import '../mixer_layers.dart' show MixerLayer;
import '../store.dart';
import '../surface_layout.dart';
import 'banks.dart';
import 'bar_keys.dart';
import 'custom_button.dart';
import 'hold_to_edit.dart';
import 'layout_panel.dart' show showMixerPages;
import 'nameplate.dart' show PageMark, mixerPageColor;
import 'not_live.dart';

/// Sidebar of the mixer: Mute groups, Pages and Outputs, so a page or an
/// output is one tap away. Everything is read from the controller (the
/// provider's own mute groups, the mixer's pages and output rows); nothing
/// here assumes a mixer model or a count.
class MixerRail extends StatefulWidget {
  final MixerController controller;

  /// The toolbar of a phone on its side. The rest then scrolls below it, and
  /// the toolbar has the pages.
  final Widget? toolbar;

  /// At the left end of the window. The keys end in line with the bar there.
  final bool left;

  /// Shown without taking input, as during an edit.
  final bool locked;
  final BarActions actions;

  /// Takes what is tapped as the action of a button, instead of doing it.
  final ValueChanged<ButtonAction>? onPick;
  const MixerRail({
    super.key,
    required this.controller,
    required this.actions,
    this.toolbar,
    this.left = false,
    this.locked = false,
    this.onPick,
  });
  @override
  State<MixerRail> createState() => _MixerRailState();
}

class _MixerRailState extends State<MixerRail> {
  MixerController get controller => widget.controller;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final large = ConsoleDensity.of(context).largeTargets;
    // The place of a key of the toolbar, and that of the others with the gap
    // to the next one.
    final barHeight = AppDesign.touchTarget + (large ? AppDesign.spaceXs : 0);
    final rowHeight = barHeight + AppDesign.spaceXs;
    const headingHeight = AppDesign.space2xl - AppDesign.spaceXs;
    // Without the bar above it there is nothing to end in line with.
    final outer = widget.toolbar == null
        ? AppDesign.spaceMd - AppDesign.spaceXs
        : 0.0;
    return Material(
        color: palette.railSurface,
        child: Padding(padding: EdgeInsets.only(
            left: widget.left ? outer : 0,
            right: widget.left ? 0 : outer),
            child: LayoutBuilder(builder: (context, box) {
          final layout = controller.surface;
          final sidebar = widget.actions.shown(layout.sidebar);
          final groupKeys =
              layout.groups ? controller.openMuteGroups : const <int>[];
          final groups = groupKeys.length;
          // One without a channel for the open mix leaves its place empty, so
          // nothing moves when a mix is chosen.
          final pages = controller.openPages;
          final selection = controller.selectionKey;
          // Short labels (A, B, 1, 2) pair up; real page names
          // keep a full-width row so they stay readable.
          final groupCols = _columns(
              [for (final g in groupKeys) controller.muteGroupLabel(g)]);
          final pageCols = _columns([for (final l in pages) l.page.name]);
          final groupRows = (groups + groupCols - 1) ~/ groupCols;
          final pageRows = (pages.length + pageCols - 1) ~/ pageCols;
          final outputs = controller.store.busRows;
          final sectionsMin = (groups > 0 ? headingHeight + rowHeight : 0) +
              (pages.isNotEmpty ? headingHeight + rowHeight : 0);
          // Above the pages, the outputs matter more and get half of the rows.
          // The last one is cut where more follow below.
          final outputsFirst = layout.sections.indexOf(RailSection.outputs) <
              layout.sections.indexOf(RailSection.pages);
          final outputRows = outputs.length +
              math.max(0, {for (final o in outputs) o.kind}.length - 1);
          final outputsShown = outputsFirst
              ? ((box.maxHeight - sectionsMin) / rowHeight / 2)
                  .floor()
                  .clamp(2, math.max(2, outputRows))
              : 2;
          final listMin = headingHeight +
              rowHeight * (outputsShown + (outputRows > outputsShown ? .5 : 0));
          final footerRows =
              ((box.maxHeight - listMin - sectionsMin) / rowHeight)
                  .floor()
                  .clamp(1, BarItem.values.length);
          final footer = math.min(
                  footerRows, (sidebar.length / 2).ceil()) *
              barHeight;
          final buttons = [
            for (final button in layout.buttons)
              (place: sidebarPlace, button: button),
          ];
          final buttonCols = box.maxWidth < CustomButtonMetrics.width * 2 ? 1 : 2;
          final buttonRows = (buttons.length / buttonCols).ceil();
          final buttonShown = buttonRows == 0
              ? 0
              : math.min(
                  buttonRows,
                  math.max(
                      1,
                      ((box.maxHeight - footer - listMin - sectionsMin) /
                              rowHeight)
                          .floor()));
          final buttonsHeight = buttonShown * rowHeight;
          // Two keys in a row; one alone has room for its name.
          final keys = widget.toolbar == null
              ? pairs(sidebar).take(footerRows).toList()
              : const <List<BarItem>>[];
          final spare = box.maxHeight -
              footer -
              buttonsHeight -
              listMin -
              (groups > 0 ? headingHeight : 0) -
              (pages.isNotEmpty ? headingHeight : 0);
          final rowsAvailable = (spare / rowHeight).floor().clamp(1, 999);
          var groupShown = groupRows;
          var pageShown = pageRows;
          if (groupRows + pageRows > rowsAvailable) {
            groupShown = groups == 0
                ? 0
                : groupRows.clamp(1, (rowsAvailable / 2).ceil());
            pageShown = pageRows == 0
                ? 0
                : (rowsAvailable - groupShown).clamp(1, pageRows);
          }
          final moreGroups = groupShown < groupRows;
          final morePages = pageShown < pageRows;
          final shownGroups =
              ((groupShown - (moreGroups ? 1 : 0)) * groupCols).clamp(0, groups);
          final shownPages = ((pageShown - (morePages ? 1 : 0)) * pageCols)
              .clamp(0, pages.length);

          final pick = widget.onPick;
          Widget heading(String label) => Semantics(
              header: true,
              child: SizedBox(
              height: headingHeight,
              child: Center(
                  child: ConsoleText(label,
                      role: ConsoleTextRole.body,
                      tone: ConsoleTextTone.muted,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis))));

          // Smaller or on two lines before it is cut.
          Widget keyLabel(String label) => ConsoleFitText([label],
              leastSize: AppDesign.smallLabel,
              wrap: true,
              style: AppDesign.type(AppDesign.controlLabel,
                  weight: FontWeight.w600));

          /// [open] marks a place that is on screen. Only what is switched
          /// [on] is filled.
          Widget key(String label, VoidCallback? onTap,
                  {bool on = false,
                  bool toggle = false,
                  bool open = false,
                  ConsoleKeyTone tone = ConsoleKeyTone.accent,
                  String? semanticLabel,
                  String? unavailableReason,
                  Widget? glyph}) =>
              SizedBox(
                  height: rowHeight,
                  child: ConsoleKey(
                      label: label,
                      semanticLabel: semanticLabel,
                      unavailableReason: unavailableReason,
                      onPressed: onTap,
                      on: on,
                      toggle: toggle,
                      tone: tone,
                      foreground: on
                          ? null
                          : open
                              ? palette.text
                              : palette.mutedText,
                      width: double.infinity,
                      height: rowHeight - AppDesign.spaceSm,
                      horizontalPadding: AppDesign.spaceSm,
                      glyph: glyph ?? keyLabel(label)));

          Widget button(PlacedButton placed) => SizedBox(
              height: rowHeight,
              child: CustomButtonKey(
                  key: ValueKey(placed.button.id),
                  controller: controller,
                  button: placed.button,
                  onHold: () =>
                      controller.edit.beginAtButton(placed.button.id)));

          Widget muteKey(int g) => key(controller.muteGroupLabel(g),
              pick == null
                  ? mixerGroupAction(context, controller.store.muteGroup(g))
                  : () => pick(ButtonAction(ButtonKind.muteGroup, '$g',
                      controller.muteGroupLabel(g))),
              on: controller.store.engine.muteGroups[g] == true,
              toggle: true,
              tone: ConsoleKeyTone.mute,
              unavailableReason: controller.store.muteGroup(g).reason,
              semanticLabel: 'Mute group ${g + 1}');

          Widget outputKey(MixerBusRow output) => SizedBox(
              height: rowHeight,
              child: MixKey(
                  controller: controller,
                  row: output,
                  height: rowHeight - AppDesign.spaceSm,
                  semanticLabel: 'Output ${output.remembered ?? output.name}',
                  onPressed: () {
                    if (pick != null) {
                      return pick(ButtonAction(
                          ButtonKind.mix, output.id, output.name));
                    }
                    controller.endGain();
                    controller.store.selectBus(output.id);
                  }));

          /// Each key in a place of its own.
          Widget grid(List<Widget> keys, int cols) => Semantics(
              // Read row by row.
              container: true,
              explicitChildNodes: true,
              child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
              child: Column(children: [
                for (var i = 0; i < keys.length; i += cols)
                  Row(children: [
                    for (var c = 0; c < cols; c++) ...[
                      if (c > 0) const SizedBox(width: AppDesign.spaceSm),
                      Expanded(
                          child: i + c < keys.length
                              ? keys[i + c]
                              : const SizedBox()),
                    ],
                  ]),
              ])));

          // Each kind of output under its name. Main stands first and has the
          // one for all of them.
          final kinds = [
            for (final kind in MixKind.values)
              if (outputs.any((o) => o.kind == kind)) kind,
          ];
          final firstOutputs = kinds.isEmpty || kinds.first == MixKind.main
              ? 'Outputs'
              : kinds.first.label;
          List<Widget> outputGroups() => [
                for (final (index, kind) in kinds.indexed) ...[
                  if (index > 0) heading(kind.label),
                  // Half a column has no room for a name beside the mark.
                  grid([
                    for (final o in outputs)
                      if (o.kind == kind) outputKey(o),
                  ], 1),
                ],
              ];

          if (widget.toolbar case final toolbar?) {
            return Column(children: [
              toolbar,
              Expanded(
                  child: NotLive.still(context, IgnorePointer(
                      ignoring: widget.locked,
                      child: ListView(padding: EdgeInsets.zero, children: [
                if (buttons.isNotEmpty)
                  IgnorePointer(
                      ignoring: pick != null,
                      child: grid([for (final b in buttons) button(b)],
                          buttonCols)),
                for (final section in layout.sections)
                  if (section == RailSection.groups && groups > 0) ...[
                    heading('Mute'),
                    grid([for (final g in groupKeys) muteKey(g)],
                        groupCols),
                  ] else if (section == RailSection.outputs) ...[
                    heading(firstOutputs),
                    ...outputGroups(),
                  ],
              ])))),
            ]);
          }

          return NotLive.still(context, IgnorePointer(ignoring: widget.locked, child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final section in layout.sections) ...switch (section) {
                RailSection.groups => [
                  if (groups > 0) ...[
                  heading('Mute'),
                  grid([
                    for (final g in groupKeys.take(shownGroups)) muteKey(g),
                    if (moreGroups)
                      Builder(
                          builder: (anchor) => key('More',
                              () => pick == null
                                  ? showMixerMuteGroups(anchor, controller)
                                  : showButtonActions(anchor, controller))),
                  ], groupCols),
                ],
                ],
                RailSection.pages => [
                if (pages.isNotEmpty) heading('Pages'),
                if (pages.isNotEmpty) grid([
                  for (var i = 0; i < shownPages; i++)
                    if (!controller.hasContentNow(pages[i].key, pages[i].page))
                      SizedBox(height: rowHeight)
                    else HoldToEdit(controller: controller,
                        onEdit: () => controller.edit.beginAtPage(pages[i].key),
                        child: _marked(context, pages[i].page,
                            open: pages[i].key == selection,
                            key(pages[i].page.name,
                        () => pick == null
                            ? controller.tapPage(pages[i].key)
                            : pick(ButtonAction(ButtonKind.page, pages[i].key,
                                pages[i].page.name)),
                        open: pages[i].key == selection,
                        semanticLabel: 'Page ${pages[i].page.name}'))),
                  if (morePages &&
                      !pages.skip(shownPages).any((page) =>
                          controller.hasContentNow(page.key, page.page)))
                    SizedBox(height: rowHeight)
                  else if (morePages)
                    Builder(
                        builder: (anchor) {
                          // The open page keeps its name in sight.
                          final hidden = pages.indexWhere(
                                  (page) => page.key == selection) >=
                              shownPages;
                          return _marked(context,
                              hidden ? controller.activeLayer : null,
                              open: hidden, key(
                              hidden ? controller.activeLayer.name : 'More',
                              () => pick == null
                                  ? showMixerPages(anchor, controller)
                                  : showButtonActions(anchor, controller),
                              open: hidden,
                              semanticLabel: 'More pages'));
                        }),
                ], pageCols),
                ],
                RailSection.outputs => [
                heading(firstOutputs),
                Expanded(
                    child: ListView(
                        padding: EdgeInsets.zero,
                        children: outputGroups())),
                ],
                },
                if (buttons.isNotEmpty)
                  IgnorePointer(
                      ignoring: pick != null,
                      child: grid([
                        for (final b in buttonShown < buttonRows
                            ? buttons.take(buttonShown * buttonCols - 1)
                            : buttons)
                          button(b),
                        if (buttonShown < buttonRows)
                          Builder(
                              builder: (anchor) => key('More',
                                  () => _moreButtons(anchor, buttons),
                                  semanticLabel: 'More buttons')),
                      ], buttonCols)),
                for (final row in keys)
                  SizedBox(
                      height: barHeight,
                      child: IgnorePointer(ignoring: pick != null, child: Padding(
                          padding: const EdgeInsets.symmetric(
                              horizontal: AppDesign.spaceXs),
                          child: Row(
                              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                              children: [
                                for (final item in row)
                                  if (row.length == 1)
                                    Expanded(child: BarKey(item,
                                        controller: controller,
                                        actions: widget.actions, wide: true))
                                  else
                                    BarKey(item,
                                        controller: controller,
                                        actions: widget.actions, badge: true),
                              ])))),
              ])));
        })));
  }

  Future<void> _moreButtons(BuildContext anchor, List<PlacedButton> buttons) =>
      showAnchoredPopover<void>(label: 'More buttons', 
          anchor,
          (popup) => ConstrainedBox(
              constraints:
                  const BoxConstraints(maxHeight: AppDesign.touchTarget * 7),
              child: ListView(
                  shrinkWrap: true,
                  primary: false,
                  padding: const EdgeInsets.all(AppDesign.spaceXs),
                  children: [
                    for (final placed in buttons)
                      if (!isButtonGone(controller, placed.button))
                      CustomButtonKey(
                          controller: controller,
                          button: placed.button,
                          onHold: () {
                            Navigator.pop(popup);
                            controller.edit.beginAtButton(placed.button.id);
                          }),
                  ])),
          width: AppDesign.touchTarget * 4);

  /// The open page has a stripe at the left, like the open mix. The colour of
  /// any other page is a dot there.
  static Widget _marked(BuildContext context, MixerLayer? page, Widget key,
      {required bool open}) {
    final palette = ConsolePalette.of(context);
    final color = page == null ? null : mixerPageColor(palette, page);
    if (color == null && !open) return key;
    return MergeSemantics(
        child: Semantics(
            selected: open,
            child: Stack(children: [
              key,
              Positioned(
                  left: AppDesign.spaceXs,
                  top: 0,
                  bottom: 0,
                  child: IgnorePointer(
                      child: Center(
                          child: PageMark(color ?? palette.text,
                              height: open
                                  ? AppDesign.spaceXl
                                  : AppDesign.spaceXs)))),
            ])));
  }

  /// Two columns when every label is short enough to fit a half-width key.
  static int _columns(List<String> labels) =>
      labels.every((l) => l.length <= 5) ? 2 : 1;
}
