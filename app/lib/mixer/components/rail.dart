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
  /// Output filter: null shows every output, otherwise one role.
  MixerBusRole? _filter;

  MixerController get controller => widget.controller;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final large = ConsoleDensity.of(context).largeTargets;
    // The height of a key in a section.
    final rowHeight = AppDesign.touchTarget + (large ? AppDesign.spaceXs : 0);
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
          final filters = <MixerBusRole>[
            for (final role in MixerBusRole.values)
              if (outputs.any((o) => o.role == role)) role,
          ];
          String roleLabel(MixerBusRole role) =>
              outputs.firstWhere((o) => o.role == role).roleLabel ??
              _roleLabel(role);
          // Outputs keep a filter row and at least two list rows. Mute groups
          // and pages share what remains.
          // Role labels need about 56 points each; a narrow rail stacks them.
          final filterCols = box.maxWidth < 2 * 56 + 3 * AppDesign.spaceXs
              ? 1
              : _columns(['All', ...filters.map(roleLabel)]);
          final filterHeight =
              filters.length > 1 ? ((filters.length + filterCols) ~/ filterCols) * rowHeight : 0.0;
          final listMin = headingHeight + rowHeight * 2;
          final sectionsMin = (groups > 0 ? headingHeight + rowHeight : 0) +
              (pages.isNotEmpty ? headingHeight + rowHeight : 0);
          final footerRows =
              ((box.maxHeight - listMin - sectionsMin) / rowHeight)
                  .floor()
                  .clamp(1, BarItem.values.length);
          final footer = math.min(
                  footerRows, (sidebar.length / 2).ceil()) *
              rowHeight;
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
          // The filter only appears when it leaves the minimum list.
          final showFilter = layout.filters && filterHeight > 0 &&
              box.maxHeight - footer - buttonsHeight - listMin - sectionsMin >=
                  filterHeight;
          final outputsMin = listMin + (showFilter ? filterHeight : 0);
          // Two keys in a row; one alone has room for its name.
          final keys = widget.toolbar == null
              ? pairs(sidebar).take(footerRows).toList()
              : const <List<BarItem>>[];
          final spare = box.maxHeight -
              footer -
              buttonsHeight -
              outputsMin -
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
          Widget heading(String label) => SizedBox(
              height: headingHeight,
              child: Center(
                  child: ConsoleText(label,
                      role: ConsoleTextRole.body,
                      tone: ConsoleTextTone.muted,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis)));

          // Smaller before it is cut.
          Widget keyLabel(String label) => ConsoleFitText([label],
              leastSize: AppDesign.smallLabel,
              style: AppDesign.type(AppDesign.controlLabel,
                  weight: FontWeight.w600));

          Widget key(String label, VoidCallback? onTap,
                  {bool on = false,
                  bool toggle = false,
                  ConsoleKeyTone tone = ConsoleKeyTone.accent,
                  Color? onColor,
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
                      onColor: onColor,
                      section: true,
                      horizontalPadding: AppDesign.spaceXs,
                      glyph: glyph ?? keyLabel(label)));

          Widget button(PlacedButton placed) => SizedBox(
              height: rowHeight,
              child: CustomButtonKey(
                  key: ValueKey(placed.button.id),
                  controller: controller,
                  button: placed.button));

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

          Widget outputKey(MixerBusRow output) =>
              key(output.name, () => pick == null
                      ? controller.store.selectBus(output.id)
                      : pick(ButtonAction(
                          ButtonKind.mix, output.id, output.name)),
                  on: output.active,
                  toggle: true,
                  // A name from last time, until the mixer sends its own.
                  glyph: output.remembered == null
                      ? null
                      : Opacity(
                          opacity: AppDesign.lastKnownOpacity,
                          child: keyLabel(output.remembered!)),
                  semanticLabel: output.remembered == null
                      ? 'Output ${output.name}'
                      : 'Output ${output.remembered}, name from last time');

          /// Keys that belong together, joined in one panel.
          Widget panel(List<Widget> keys, int cols) => Padding(
              padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
              child: ConsoleSections(children: [
                ConsoleSectionGrid(
                    columns: cols, height: rowHeight, children: keys),
              ]));

          /// Buttons with a look of their own.
          Widget grid(List<Widget> keys, int cols) => Padding(
              padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
              child: Column(children: [
                for (var i = 0; i < keys.length; i += cols)
                  Row(children: [
                    for (var c = 0; c < cols; c++) ...[
                      if (c > 0) const SizedBox(width: AppDesign.spaceXs),
                      Expanded(
                          child: i + c < keys.length
                              ? keys[i + c]
                              : const SizedBox()),
                    ],
                  ]),
              ]));

          final activeFilter =
              showFilter && filters.contains(_filter) ? _filter : null;
          final listed = [
            for (final o in outputs)
              if (activeFilter == null || o.role == activeFilter) o,
          ];

          if (widget.toolbar case final toolbar?) {
            return Column(children: [
              toolbar,
              Expanded(
                  child: IgnorePointer(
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
                    panel([for (final g in groupKeys) muteKey(g)],
                        groupCols),
                  ] else if (section == RailSection.outputs) ...[
                    heading('Outputs'),
                    if (outputs.isNotEmpty)
                      panel([
                        for (final output in outputs) outputKey(output),
                      ], 1),
                  ],
              ]))),
            ]);
          }

          return IgnorePointer(ignoring: widget.locked, child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final section in layout.sections) ...switch (section) {
                RailSection.groups => [
                  if (groups > 0) ...[
                  heading('Mute'),
                  panel([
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
                if (pages.isNotEmpty) panel([
                  for (var i = 0; i < shownPages; i++)
                    if (!controller.hasContentNow(pages[i].key, pages[i].page))
                      ColoredBox(color: palette.sectionKey)
                    else HoldToEdit(controller: controller,
                        onEdit: () => controller.edit.beginAtPage(pages[i].key),
                        child: _marked(context, pages[i].page,
                            on: pages[i].key == selection,
                            key(pages[i].page.name,
                        () => pick == null
                            ? controller.openPage(pages[i].key)
                            : pick(ButtonAction(ButtonKind.page, pages[i].key,
                                pages[i].page.name)),
                        on: pages[i].key == selection,
                        toggle: true,
                        onColor: mixerPageColor(
                            ConsolePalette.of(context), pages[i].page),
                        semanticLabel: 'Page ${pages[i].page.name}'))),
                  if (morePages &&
                      !pages.skip(shownPages).any((page) =>
                          controller.hasContentNow(page.key, page.page)))
                    ColoredBox(color: palette.sectionKey)
                  else if (morePages)
                    Builder(
                        builder: (anchor) {
                          // The open page keeps its name in sight.
                          final hidden = pages.indexWhere(
                                  (page) => page.key == selection) >=
                              shownPages;
                          return key(
                              hidden ? controller.activeLayer.name : 'More',
                              () => pick == null
                                  ? showMixerPages(anchor, controller)
                                  : showButtonActions(anchor, controller),
                              on: hidden,
                              semanticLabel: 'More pages');
                        }),
                ], pageCols),
                ],
                RailSection.outputs => [
                heading('Outputs'),
                if (showFilter)
                  panel([
                    key('All', () => setState(() => _filter = null),
                        on: activeFilter == null,
                        toggle: true,
                        semanticLabel: 'Show all outputs'),
                    for (final role in filters)
                      key(roleLabel(role), () => setState(() => _filter = role),
                          on: activeFilter == role,
                          toggle: true,
                          semanticLabel: 'Show ${roleLabel(role)} outputs'),
                  ], filterCols),
                Expanded(
                    child: ListView(
                        padding: EdgeInsets.only(
                            top: showFilter ? AppDesign.spaceXs : 0),
                        children: [
                      if (listed.isNotEmpty)
                        panel([
                          for (final output in listed) outputKey(output),
                        ], 1),
                    ])),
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
                      height: rowHeight,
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
              ]));
        })));
  }

  Future<void> _moreButtons(BuildContext anchor, List<PlacedButton> buttons) =>
      showAnchoredPopover<void>(
          anchor,
          (_) => ConstrainedBox(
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
                          controller: controller, button: placed.button),
                  ])),
          width: AppDesign.touchTarget * 4);

  /// The colour of a page along the edge of its key. The open one is filled
  /// with it.
  static Widget _marked(BuildContext context, MixerLayer page, Widget key,
      {required bool on}) {
    final color = mixerPageColor(ConsolePalette.of(context), page);
    if (color == null || on) return key;
    return Stack(children: [
      key,
      Positioned(
          left: AppDesign.spaceXs / 2,
          top: 0,
          bottom: 0,
          child: IgnorePointer(child: Center(child: PageMark(color)))),
    ]);
  }

  /// Two columns when every label is short enough to fit a half-width key.
  static int _columns(List<String> labels) =>
      labels.every((l) => l.length <= 5) ? 2 : 1;

  static String _roleLabel(MixerBusRole role) => switch (role) {
        MixerBusRole.main => 'Main',
        MixerBusRole.aux => 'Aux',
        MixerBusRole.other => 'Other',
      };
}
