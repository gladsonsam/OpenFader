import 'package:material_ui/material_ui.dart';

import '../../settings/prefs.dart';
import '../../ui/console.dart';
import '../controller.dart';
import '../store.dart';
import 'banks.dart';

/// Right rail of the mixer: Mute groups, Layers and Outputs, so a layer or an
/// output is one tap away. Everything is read from the controller (the
/// provider's own mute groups, banks, app layers and output rows); nothing
/// here assumes a mixer model or a count.
class MixerRail extends StatefulWidget {
  final MixerController controller;
  const MixerRail({super.key, required this.controller});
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
          final layout = PrefsService.instance.surface(controller.mixerScope);
          final groups = layout.groups ? controller.muteGroupCount : 0;
          final layers = _layerEntries();
          // Short labels (A, B, 1, 2) pair up; real bank and layer names
          // keep a full-width row so they stay readable.
          final groupCols = _columns(
              [for (var g = 0; g < groups; g++) controller.muteGroupLabel(g)]);
          final layerCols = _columns([for (final l in layers) l.label]);
          final groupRows = (groups + groupCols - 1) ~/ groupCols;
          final layerRows = (layers.length + layerCols - 1) ~/ layerCols;
          final outputs = controller.store.busRows;
          final filters = <MixerBusRole>[
            for (final role in MixerBusRole.values)
              if (outputs.any((o) => o.role == role)) role,
          ];
          String roleLabel(MixerBusRole role) =>
              outputs.firstWhere((o) => o.role == role).roleLabel ??
              _roleLabel(role);
          final hasPages = controller.pageCount > 1;
          final hasSolo = controller.hasSolo;
          final footer = (hasSolo ? rowHeight : 0.0) +
              (hasPages ? rowHeight * 2 : 0.0);
          // Outputs keep a filter row and at least two list rows. Mute groups
          // and layers share what remains.
          // Role labels need about 56 points each; a narrow rail stacks them.
          final filterCols = box.maxWidth < 2 * 56 + 3 * AppDesign.spaceXs
              ? 1
              : _columns(['All', ...filters.map(roleLabel)]);
          final filterHeight =
              filters.length > 1 ? ((filters.length + filterCols) ~/ filterCols) * rowHeight : 0.0;
          final listMin = headingHeight + rowHeight * 2;
          final sectionsMin = (groups > 0 ? headingHeight + rowHeight : 0) +
              (layers.isNotEmpty ? headingHeight + rowHeight : 0);
          // The filter only appears when it leaves the minimum list.
          final showFilter = layout.filters && filterHeight > 0 &&
              box.maxHeight - footer - listMin - sectionsMin >= filterHeight;
          final outputsMin = listMin + (showFilter ? filterHeight : 0);
          final spare = box.maxHeight -
              footer -
              outputsMin -
              (groups > 0 ? headingHeight : 0) -
              (layers.isNotEmpty ? headingHeight : 0);
          final rowsAvailable = (spare / rowHeight).floor().clamp(1, 999);
          var groupShown = groupRows;
          var layerShown = layerRows;
          if (groupRows + layerRows > rowsAvailable) {
            groupShown = groups == 0
                ? 0
                : groupRows.clamp(1, (rowsAvailable / 2).ceil());
            layerShown = layerRows == 0
                ? 0
                : (rowsAvailable - groupShown).clamp(1, layerRows);
          }
          final moreGroups = groupShown < groupRows;
          final moreLayers = layerShown < layerRows;
          final shownGroups =
              ((groupShown - (moreGroups ? 1 : 0)) * groupCols).clamp(0, groups);
          final shownLayers = ((layerShown - (moreLayers ? 1 : 0)) * layerCols)
              .clamp(0, layers.length);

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

          return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (groups > 0) ...[
                  heading('Mute'),
                  grid([
                    for (var g = 0; g < shownGroups; g++)
                      key(controller.muteGroupLabel(g),
                          () => controller.toggleMuteGroup(g),
                          on: controller.store.engine.muteGroups[g] == true,
                          toggle: true,
                          tone: ConsoleKeyTone.mute,
                          semanticLabel: 'Mute group ${g + 1}'),
                    if (moreGroups)
                      Builder(
                          builder: (anchor) => key('More',
                              () => showMixerMuteGroups(anchor, controller))),
                  ], groupCols),
                ],
                if (layers.isNotEmpty) heading('Layers'),
                grid([
                  for (var i = 0; i < shownLayers; i++)
                    key(layers[i].label, () => layers[i].select(),
                        on: layers[i].active,
                        toggle: true,
                        semanticLabel: 'Layer ${layers[i].label}'),
                  if (moreLayers)
                    Builder(
                        builder: (anchor) => key('More',
                            () => showMixerBanks(anchor, controller))),
                ], layerCols),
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
                      for (final output in listed)
                        key(output.name,
                            () => controller.store.selectBus(output.id),
                            on: output.active,
                            toggle: true,
                            semanticLabel: 'Output ${output.name}'),
                    ])),
                if (hasPages) ...[
                  Center(
                      child: ConsoleIconButton(
                          label: 'Previous channels',
                          onPressed: controller.page > 0
                              ? () => controller.nextPage(-1)
                              : null,
                          child: const Icon(Icons.chevron_left))),
                  Center(
                      child: ConsoleText(
                          '${controller.page + 1}/${controller.pageCount}',
                          role: ConsoleTextRole.minor)),
                  Center(
                      child: ConsoleIconButton(
                          label: 'Next channels',
                          onPressed: controller.page + 1 < controller.pageCount
                              ? () => controller.nextPage(1)
                              : null,
                          child: const Icon(Icons.chevron_right))),
                ],
                if (hasSolo)
                  Padding(
                      padding: const EdgeInsets.symmetric(
                          horizontal: AppDesign.spaceXs),
                      child: key(
                          'Clear solos',
                          controller.store.canClearSolos
                              ? controller.store.clearSolos
                              : null,
                          tone: ConsoleKeyTone.solo,
                          unavailableReason: 'No channel is soloed',
                          on: true)),
              ]);
        }));
  }

  /// Native banks first, then the app's own layers. The active entry is the
  /// controller's current selection, so a layer and a bank never both light.
  List<_LayerEntry> _layerEntries() {
    final selection = controller.selectionKey;
    final banks = [
      for (final bank in controller.store.banks)
        _LayerEntry(bank.label, bank.key == selection,
            () => controller.setBank(bank.key)),
    ];
    final layers = [
      for (final layer in PrefsService.instance.mixerLayers)
        _LayerEntry(layer.name, selection == 'layer:${layer.id}',
            () => controller.setActiveLayer(layer.id)),
    ];
    return PrefsService.instance.surface(controller.mixerScope).layersFirst
        ? [...layers, ...banks] : [...banks, ...layers];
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

class _LayerEntry {
  final String label;
  final bool active;
  final VoidCallback select;
  const _LayerEntry(this.label, this.active, this.select);
}
