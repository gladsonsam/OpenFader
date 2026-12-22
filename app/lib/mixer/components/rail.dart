import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../store.dart';
import '../surface_layout.dart';
import 'banks.dart';
import 'bar_keys.dart';
import 'layout_panel.dart' show showMixerPages;

/// Sidebar of the mixer: Mute groups, Pages and Outputs, so a page or an
/// output is one tap away. Everything is read from the controller (the
/// provider's own mute groups, the mixer's pages and output rows); nothing
/// here assumes a mixer model or a count.
class MixerRail extends StatefulWidget {
  final MixerController controller;

  /// The toolbar of a phone on its side. The rest then scrolls below it, and
  /// the toolbar has the pages.
  final Widget? toolbar;

  /// Shown without taking input, as during an edit.
  final bool locked;
  final BarActions actions;
  const MixerRail({
    super.key,
    required this.controller,
    required this.actions,
    this.toolbar,
    this.locked = false,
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
    final keySize = large ? ConsoleKeySize.regular : ConsoleKeySize.compact;
    // Rows keep the touch target; a compact painted key sits centred in it.
    final rowHeight = AppDesign.touchTarget + (large ? AppDesign.spaceXs : 0);
    const headingHeight = AppDesign.space2xl - AppDesign.spaceXs;
    return Material(
        color: palette.processingPanel,
        child: LayoutBuilder(builder: (context, box) {
          final layout = controller.surface;
          final groups = layout.groups ? controller.muteGroupCount : 0;
          final pages = controller.pages;
          final selection = controller.selectionKey;
          // Short labels (A, B, 1, 2) pair up; real page names
          // keep a full-width row so they stay readable.
          final groupCols = _columns(
              [for (var g = 0; g < groups; g++) controller.muteGroupLabel(g)]);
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
                  footerRows, (layout.sidebar.length / 2).ceil()) *
              rowHeight;
          // The filter only appears when it leaves the minimum list.
          final showFilter = layout.filters && filterHeight > 0 &&
              box.maxHeight - footer - listMin - sectionsMin >= filterHeight;
          final outputsMin = listMin + (showFilter ? filterHeight : 0);
          // Two keys in a row; one alone has room for its name.
          final keys = widget.toolbar == null
              ? pairs(layout.sidebar).take(footerRows).toList()
              : const <List<BarItem>>[];
          final spare = box.maxHeight -
              footer -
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

          Widget heading(String label) => SizedBox(
              height: headingHeight,
              child: Center(
                  child: ConsoleText(label,
                      role: ConsoleTextRole.body,
                      tone: ConsoleTextTone.muted,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis)));

          Widget key(String label, VoidCallback? onTap,
                  {bool on = false,
                  bool toggle = false,
                  ConsoleKeyTone tone = ConsoleKeyTone.accent,
                  String? semanticLabel,
                  String? unavailableReason}) =>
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
                      size: keySize,
                      expand: true,
                      horizontalPadding: AppDesign.spaceXs));

          Widget muteKey(int g) => key(controller.muteGroupLabel(g),
              () => controller.toggleMuteGroup(g),
              on: controller.store.engine.muteGroups[g] == true,
              toggle: true,
              tone: ConsoleKeyTone.mute,
              semanticLabel: 'Mute group ${g + 1}');

          Widget outputKey(MixerBusRow output) =>
              key(output.name, () => controller.store.selectBus(output.id),
                  on: output.active,
                  toggle: true,
                  semanticLabel: 'Output ${output.name}');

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
                for (final section in layout.sections)
                  if (section == RailSection.groups && groups > 0) ...[
                    heading('Mute'),
                    grid([for (var g = 0; g < groups; g++) muteKey(g)],
                        groupCols),
                  ] else if (section == RailSection.outputs) ...[
                    heading('Outputs'),
                    grid([for (final output in outputs) outputKey(output)], 1),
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
                  grid([
                    for (var g = 0; g < shownGroups; g++) muteKey(g),
                    if (moreGroups)
                      Builder(
                          builder: (anchor) => key('More',
                              () => showMixerMuteGroups(anchor, controller))),
                  ], groupCols),
                ],
                ],
                RailSection.pages => [
                if (pages.isNotEmpty) heading('Pages'),
                grid([
                  for (var i = 0; i < shownPages; i++)
                    key(pages[i].page.name,
                        () => controller.openPage(pages[i].key),
                        on: pages[i].key == selection,
                        toggle: true,
                        semanticLabel: 'Page ${pages[i].page.name}'),
                  if (morePages)
                    Builder(
                        builder: (anchor) {
                          // The open page keeps its name in sight.
                          final hidden = pages.indexWhere(
                                  (page) => page.key == selection) >=
                              shownPages;
                          return key(
                              hidden ? controller.activeLayer.name : 'More',
                              () => showMixerPages(anchor, controller),
                              on: hidden,
                              semanticLabel: 'More pages');
                        }),
                ], pageCols),
                ],
                RailSection.outputs => [
                heading('Outputs'),
                if (showFilter)
                  grid([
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
                        padding: const EdgeInsets.symmetric(
                            horizontal: AppDesign.spaceXs),
                        children: [
                      for (final output in listed) outputKey(output),
                    ])),
                ],
                },
                for (final row in keys)
                  SizedBox(
                      height: rowHeight,
                      child: Padding(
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
                              ]))),
              ]));
        }));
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
