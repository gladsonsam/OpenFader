import 'dart:async';

import '../../core/mix_copy.dart';
import '../../core/local_group.dart' show LocalGroupMenu;
import '../../core/monitor_group.dart';
import '../../core/send_tap_batch.dart';
import '../design.dart';
import '../../ui/console.dart';
import 'package:material_ui/material_ui.dart';
import '../controller.dart';
import 'gain_faders.dart';
import 'mix_copy.dart';
import 'mix_draft.dart';
import 'local_group.dart';
import 'monitor_group.dart';
import 'monitor_presets.dart';
import 'send_tap_batch.dart';
import '../store.dart';
import '../../settings/prefs.dart';
import 'toggle.dart';

Future<void> showMixerLayout(BuildContext context, MixerController controller,
    ValueChanged<MixerDestination> onNavigate,
    {bool? locked, VoidCallback? onLock}) async {
  final action = await showAnchoredMenu<VoidCallback>(context, [
    if (locked != null && onLock != null)
      PopupMenuItem(
          height: 48,
          value: onLock,
          child: Text(locked ? 'Unlock channel' : 'Lock channel')),
    for (final bank in controller.store.banks)
      PopupMenuItem(
          height: 48,
          value: () => controller.setBank(bank.key),
          child: Row(children: [
            Expanded(child: Text(bank.label)),
            if (bank.key == controller.store.bank)
              Icon(Icons.check,
                  color: ConsolePalette.of(context).accent, size: 18),
          ])),
    const PopupMenuDivider(),
    PopupMenuItem(
        height: 48,
        value: () => showMixerGroupMembership(context, controller),
        child: const Text('Group members')),
    PopupMenuItem(
        height: 48,
        value: () => showMixerBuses(context, controller),
        child: const Text('Master bus')),
    if (controller.muteGroupCount > 0)
      PopupMenuItem(
          height: 48,
          value: () => showMixerMuteGroups(context, controller),
          child: const Text('Mute groups')),
  ]);
  if (context.mounted) action?.call();
}

typedef _MixTool = ({
  String label,
  IconData icon,
  Future<void> Function() open,
});

Future<void> showMixerBuses(
    BuildContext context, MixerController controller) async {
  final store = controller.store;
  final epoch = store.connectionEpoch;
  final wide = store.busRows.length > 5;
  final copyMenu = store.inspectMixCopy();
  final Future<Object?> groupMenu = store.sendsOnFaders
      ? store.inspectMonitorGroups()
      : store.inspectLocalGroups();
  final tapMenu = store.inspectSendTaps();
  final menuChanges = Listenable.merge([controller, store.mixDraft]);
  if (store.masterProcessingTarget == 'main') {
    unawaited(store.inspectMixDraft());
  }
  _MixTool? tool;

  List<_MixTool> tools(MixCopyMenu? copy, Object? groups,
      SendTapMenu? taps) => [
    if (copy != null && copy.destinations.isNotEmpty && store.mixCopyCurrent(copy))
      (label: 'Copy mix', icon: Icons.copy_outlined, open: () async {
        try {
          if (store.mixCopyCurrent(copy)) await showMixCopy(context, store, copy);
        } finally {
          store.closeMixCopy(copy);
        }
      }),
    if (copy != null && store.monitorPresetsCurrent(copy))
      (label: 'Presets', icon: Icons.bookmarks_outlined, open: () async {
        try {
          if (store.monitorPresetsCurrent(copy)) {
            await showMonitorPresets(context, store, copy);
          }
        } finally {
          store.closeMixCopy(copy);
        }
      }),
    if (store.masterProcessingTarget == 'main' &&
        (store.mixDraft.value.canPull || store.mixDraft.value.draft != null))
      (label: 'Mix draft', icon: Icons.edit_note_outlined, open: () async {
        if (store.masterProcessingTarget != 'main') return;
        controller.midi.disarm();
        await showMixDraft(context, store);
      }),
    if (groups is LocalGroupMenu && store.localGroupsCurrent(groups))
      (label: 'Groups', icon: Icons.groups_outlined,
          open: () => showLocalGroups(context, store, groups)),
    if (groups is MonitorGroupMenu && store.monitorGroupsCurrent(groups))
      (label: 'Groups', icon: Icons.groups_outlined,
          open: () => showMonitorGroups(context, controller, groups)),
    if (taps != null && store.sendTapsCurrent(taps))
      (label: 'Tap points', icon: Icons.call_split,
          open: () => showSendTaps(context, store, taps)),
  ];

  Widget mixGrid(BuildContext panel, Widget? _) {
    if (store.connectionEpoch != epoch || !controller.connected) {
      return const Padding(
          padding: EdgeInsets.all(16), child: Text('Mix unavailable'));
    }
    // Destinations can arrive separately after recovery. Keep taps attached
    // to their original destination if a row appears above the pointer.
    final rows = store.busRows;
    final palette = ConsolePalette.of(panel);
    final gain = store.gainFadersAvailable;
    return GridView.builder(
        padding: const EdgeInsets.all(8),
        shrinkWrap: true,
        itemCount: rows.length + (gain ? 1 : 0),
        gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: wide ? 2 : 1,
            mainAxisExtent: 48,
            mainAxisSpacing: 4,
            crossAxisSpacing: 4),
        itemBuilder: (_, index) {
          if (index == rows.length) {
            return TextButton.icon(
                key: const ValueKey('gain-faders'),
                style: TextButton.styleFrom(
                    backgroundColor: palette.well,
                    foregroundColor: palette.text,
                    padding: const EdgeInsets.symmetric(horizontal: 8)),
                icon: Icon(Icons.mic_none, size: 18, color: palette.phantom),
                label: const Text('Gain'),
                onPressed: () {
                  tool = (label: 'Gain', icon: Icons.mic_none,
                      open: () => showGainFaders(context, controller));
                  Navigator.pop(panel);
                });
          }
          final row = rows[index];
          final color = row.active ? palette.accent : palette.text;
          final button = Semantics(
              key: ValueKey(row.id),
              selected: row.active,
              label: row.sub,
              child: TextButton(
                  onPressed: () => Navigator.pop(panel, row.id),
                  style: TextButton.styleFrom(
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      foregroundColor: color,
                      backgroundColor: row.active ? palette.selected : palette.well,
                      shape: const RoundedRectangleBorder(
                          borderRadius: AppDesign.radius)),
                  child: Row(children: [
                    Expanded(child: Text(row.name,
                        style: mixerType(context, 15, color: color, weight: FontWeight.w600),
                        maxLines: 1, overflow: TextOverflow.ellipsis)),
                    if (row.insert)
                      Icon(Icons.swap_horiz, color: palette.amber, size: 17,
                          semanticLabel: 'Insert'),
                    if (row.muted)
                      Icon(Icons.volume_off_outlined, color: palette.mute, size: 17),
                    if (row.active) Icon(Icons.check, size: 18, color: color),
                  ])));
          if (!row.active) return button;
          // Independent reads keep earlier actions available while the
          // remaining provider capabilities arrive.
          return FutureBuilder<MixCopyMenu?>(
              key: ValueKey(row.id),
              future: copyMenu,
              builder: (_, copy) => FutureBuilder<Object?>(
                  future: groupMenu,
                  builder: (_, groups) => FutureBuilder<SendTapMenu?>(
                      future: tapMenu,
                      builder: (anchor, taps) {
                        final actions = tools(copy.data, groups.data, taps.data);
                        if (actions.isEmpty) return button;
                        final direct = actions.singleOrNull;
                        return Row(children: [
                          Expanded(child: button),
                          Builder(builder: (anchor) => IconButton(
                              tooltip: direct?.label ?? 'Mix actions',
                              color: color,
                              icon: Icon(direct?.icon ?? Icons.more_horiz, size: 20),
                              onPressed: () async {
                                final action = direct ?? await showAnchoredMenu<_MixTool>(
                                  anchor, [
                                    for (final option in actions)
                                      PopupMenuItem(
                                          height: 48,
                                          value: option,
                                          child: Row(children: [
                                            Icon(option.icon, size: 18),
                                            const SizedBox(width: 10),
                                            Text(option.label),
                                          ])),
                                  ],
                                );
                                if (action == null || !panel.mounted) return;
                                tool = action;
                                Navigator.pop(panel);
                              })),
                        ]);
                      })));
        });
  }

  final selected = await showAnchoredPopover<String>(context,
      (_) => ListenableBuilder(listenable: menuChanges, builder: mixGrid),
      width: wide ? 332 : 222);
  if (tool case final action?) {
    if (context.mounted && store.connectionEpoch == epoch) await action.open();
    return;
  }
  if (context.mounted &&
      controller.connected &&
      controller.store.connectionEpoch == epoch &&
      selected != null &&
      controller.store.busRows.any((bus) => bus.id == selected)) {
    controller.store.selectBus(selected);
  }
}

/// The fixed master has no pan control. Use that position to change the
/// destination without leaving the faders, including on a narrow phone.
class MixerMixPicker extends StatelessWidget {
  final MixerController controller;
  const MixerMixPicker({super.key, required this.controller});

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final canPick = controller.store.busRows.length > 1 ||
        controller.store.gainFadersAvailable;
    final active = controller.store.sendsOnFaders;
    final action = canPick ? () => showMixerBuses(context, controller) : null;
    return Semantics(
        button: true,
        excludeSemantics: true,
        enabled: canPick,
        label: '${active ? 'Sends' : 'Mix'}, ${controller.store.masterName}',
        onTap: action,
        child: TextButton(
            style: TextButton.styleFrom(
                padding: const EdgeInsets.symmetric(horizontal: 4),
                backgroundColor: active ? palette.accent : palette.control,
                foregroundColor: active ? palette.onAccent : palette.text,
                shape: const RoundedRectangleBorder(
                    borderRadius: AppDesign.radius)),
            onPressed: action,
            child: FittedBox(
                fit: BoxFit.scaleDown,
                child: Row(mainAxisSize: MainAxisSize.min, children: [
                  Text(active ? 'Sends' : 'Mix'),
                  if (canPick) const Icon(Icons.expand_more, size: 18),
                ]))));
  }
}

// Both the strip button and keyboard shortcut take this path. The store
// captures an exact reviewed scope, including the current mixer session.
Future<void> mixerSoloAction(BuildContext context, MixerController controller,
    [MixerChannel? channel]) async {
  if (channel != null && !channel.master && channel.channel == null) return;
  final review = controller.store.soloReview(channel == null
      ? null
      : channel.master
          ? -1
          : channel.channel);
  if (review == null) {
    if (channel != null) {
      controller.toggleSolo(channel);
    } else {
      controller.store.clearSolos();
    }
    return;
  }
  await _reviewMixerAction(context, review);
}

VoidCallback? _groupAction(BuildContext context, MixerMuteGroup state) {
  final review = state.review;
  return review == null ? state.toggle : () => _reviewMixerAction(context, review);
}

Future<void> _reviewMixerAction(
    BuildContext context, MixerActionReview review) async {
  final approved = await showConsoleDialog<bool>(
    context,
    builder: (context) => ConsoleDialog(
      title: review.title,
      message: review.detail,
      actions: consoleDialogActions(context,
          confirmLabel: review.action,
          onConfirm: () => Navigator.pop(context, true)),
    ),
  );
  if (context.mounted && approved == true) review.confirm();
}

Widget _sheetGroup(BuildContext context, MixerController controller, int g) {
  final state = controller.store.muteGroup(g);
  final label = controller.muteGroupLabel(g);
  return MixerToggle(
    fontSize: AppDesign.body,
    label: label,
    channelName: 'Mute group ${g + 1}',
    on: state.muted ?? false,
    unavailableReason: state.muted == null
        ? state.reason ?? 'Group unavailable'
        : state.reason,
    activeColor: ConsolePalette.of(context).mute,
    activeForeground: ConsolePalette.of(context).onDanger,
    onPressed: _groupAction(context, state),
  );
}

Future<void> showMixerMuteGroups(
  BuildContext anchor,
  MixerController controller,
) => showAnchoredPopover<void>(
  anchor,
  (_) => SingleChildScrollView(
    primary: false,
    child: Padding(
      padding: const EdgeInsets.all(AppDesign.spaceSm),
      child: ListenableBuilder(
        listenable: controller,
        builder: (context, _) => LayoutBuilder(
          builder: (context, box) {
            final columns =
                box.maxWidth >= AppDesign.touchTarget * 2 + AppDesign.spaceSm
                ? 2
                : 1;
            final keyWidth =
                (box.maxWidth - AppDesign.spaceSm * (columns - 1)) / columns;
            return ConsoleActionGroup(
              children: [
                for (var g = 0; g < controller.muteGroupCount; g++)
                  SizedBox(
                    width: keyWidth,
                    child: _sheetGroup(context, controller, g),
                  ),
              ],
            );
          },
        ),
      ),
    ),
  ),
  width: AppDesign.touchTarget * 6 + AppDesign.spaceSm * 3,
);

Future<void> showMixerBanks(BuildContext anchor, MixerController controller) =>
    showAnchoredPopover<void>(
      anchor,
      (popupContext) => ListenableBuilder(
        listenable: controller,
        builder: (context, _) {
          final banks = controller.store.banks;
          final layers = PrefsService.instance.mixerLayers;
          Widget choice(String label, bool active, VoidCallback select) =>
              ListTile(
                dense: true,
                minTileHeight: AppDesign.touchTarget,
                minVerticalPadding: 0,
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceSm,
                ),
                selected: active,
                title: Tooltip(
                  message: label,
                  child: ConsoleText(
                    label,
                    role: ConsoleTextRole.controlLabel,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                trailing: active
                    ? Icon(
                        Icons.check,
                        color: ConsolePalette.of(context).accent,
                        size: AppDesign.sectionTitle,
                      )
                    : null,
                onTap: () {
                  select();
                  Navigator.pop(popupContext);
                },
              );
          return ListView(
            primary: false,
            shrinkWrap: true,
            padding: const EdgeInsets.all(AppDesign.spaceXs),
            children: [
              for (var i = 0; i < banks.length; i++)
                choice(
                  banks[i].label,
                  !controller.isCustomLayerActive &&
                      banks[i].key == controller.store.bank,
                  () => controller.setBank(banks[i].key),
                ),
              for (var i = 0; i < layers.length; i++)
                choice(
                  layers[i].name,
                  controller.isCustomLayerActive &&
                      controller.activeLayer.id == layers[i].id,
                  () => controller.setActiveLayer(layers[i].id),
                ),
            ],
          );
        },
      ),
    );

Future<void> showMixerGroupMembership(
        BuildContext context, MixerController controller) =>
    showConsoleDialog<void>(context,
        builder: (_) => _GroupMembership(controller));

class _GroupMembership extends StatefulWidget {
  final MixerController controller;
  const _GroupMembership(this.controller);
  @override
  State<_GroupMembership> createState() => _GroupMembershipState();
}

class _GroupMembershipState extends State<_GroupMembership> {
  String? selected, status;
  bool pending = false;
  @override
  Widget build(BuildContext context) {
    final store = widget.controller.store;
    return ListenableBuilder(
        listenable: store,
        builder: (context, _) {
          final targets = [
            for (final strip in store.assignmentStrips)
              if (store.captureNameTarget(strip.ch) case final target?)
                (strip.name, target)
          ];
          final choices = <String, String>{};
          for (final (_, target) in targets) {
            for (final choice
                in store.assignmentsForChannel(target, includeUnknown: true)) {
              if (RegExp(r'^dca[0-9]+_assign$').hasMatch(choice.id) ||
                  choice.id.startsWith('mute_group:')) {
                choices.putIfAbsent(choice.id, () => choice.label);
              }
            }
          }
          for (var group = 0;
              group < widget.controller.muteGroupCount;
              group++) {
            choices.putIfAbsent(
                'mute_group:$group',
                () => widget.controller.muteGroupLabel(group));
          }
          final id = choices.containsKey(selected)
              ? selected
              : choices.keys.firstOrNull;
          return PopScope(
              canPop: !pending,
              child: ConsoleDialog(
                title: 'Group members',
                scrollable: false,
                content: SizedBox(
                    width: 380,
                    child: Column(mainAxisSize: MainAxisSize.min, children: [
                      if (id == null)
                        Text(!store.engine.capsReady || targets.isEmpty
                            ? 'Loading group memberships…'
                            : 'No group assignments are advertised for these strips.')
                      else ...[
                        DropdownButton<String>(
                            value: id,
                            isExpanded: true,
                            items: [
                              for (final entry in choices.entries)
                                DropdownMenuItem(
                                    value: entry.key, child: Text(entry.value))
                            ],
                            onChanged: pending
                                ? null
                                : (value) => setState(() {
                                      selected = value;
                                      status = null;
                                    })),
                        Flexible(
                            child: SingleChildScrollView(
                                child: Column(children: [
                          for (final (name, target) in targets)
                            if (store
                                    .assignmentsForChannel(target,
                                        includeUnknown: true)
                                    .any((c) => c.id == id) ||
                                id.startsWith('mute_group:'))
                              Builder(builder: (context) {
                                final current =
                                    store.assignmentForChannel(target, id);
                                final error =
                                    store.assignmentEditError(target, id);
                                if (current == null) {
                                  return ListTile(
                                    title:
                                        Text(name.isEmpty ? target.key : name),
                                    subtitle: Text(
                                        '${target.key}\nMembership unavailable or still loading.'),
                                    trailing: const Text('Unavailable'),
                                  );
                                }
                                final label = name.isEmpty ? target.key : name;
                                return ConsolePreferenceRow(
                                    label: label,
                                    description: error == null
                                        ? target.key
                                        : '${target.key}\n$error',
                                    trailing: ConsoleToggle(
                                    label: label,
                                    value: current == true,
                                    onChanged: pending || error != null
                                        ? null
                                        : (value) async {
                                            setState(() {
                                              pending = true;
                                              status = null;
                                            });
                                            final result =
                                                await store.assignChannel(
                                                    target, id, value,
                                                    expected: current);
                                            if (!mounted) return;
                                            setState(() {
                                              pending = false;
                                              status = result.error ??
                                                  'Assignment state observed.';
                                            });
                                          }));
                              }),
                        ]))),
                      ],
                      if (pending || status != null)
                        Text(pending ? 'Sending assignment…' : status!),
                    ])),
                actions: [
                  ConsoleButton(
                      label: 'Close',
                      variant: ConsoleButtonVariant.quiet,
                      size: ConsoleButtonSize.regular,
                      onPressed: pending ? null : () => Navigator.pop(context))
                ],
              ));
        });
  }
}
