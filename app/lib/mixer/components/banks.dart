import 'dart:async';

import '../../core/mix_copy.dart';
import '../../core/local_group.dart' show LocalGroupMenu;
import '../../core/monitor_group.dart';
import '../../core/send_tap_batch.dart';
import '../../ui/console.dart';
import '../../ui/controls/console_key_body.dart';
import 'package:material_ui/material_ui.dart';
import '../controller.dart';
import 'fader.dart' show PanelSection;
import 'gain_faders.dart';
import 'mix_copy.dart';
import 'mix_draft.dart';
import 'local_group.dart';
import 'monitor_group.dart';
import 'monitor_presets.dart';
import 'send_tap_batch.dart';
import '../store.dart';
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
    for (final (:key, :page) in controller.shownPages)
      PopupMenuItem(
          height: 48,
          value: () => controller.openPage(key),
          child: Row(children: [
            Expanded(
                child: Text(page.name,
                    maxLines: 1, overflow: TextOverflow.ellipsis)),
            if (key == controller.selectionKey)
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

/// Whether the connected mixer has any of the tools for a mix.
bool hasMixTools(MixerController controller) {
  final store = controller.store;
  return store.gainFadersOffered ||
      const [
        'mix_copy',
        'monitor_presets',
        'monitor_groups',
        'local_groups',
        'send_taps',
        'mix_draft',
      ].any(store.engine.offers);
}

/// What can be done with the mix on the faders. A tool that is not for this
/// mix is dimmed, and one this mixer does not have is left out.
Future<void> showMixTools(
    BuildContext context, MixerController controller) async {
  final store = controller.store;
  final engine = store.engine;
  final epoch = store.connectionEpoch;
  final copyMenu = store.inspectMixCopy();
  final Future<Object?> groupMenu = store.sendsOnFaders
      ? store.inspectMonitorGroups()
      : store.inspectLocalGroups();
  final tapMenu = store.inspectSendTaps();
  if (store.masterProcessingTarget == 'main') {
    unawaited(store.inspectMixDraft());
  }

  List<(String, IconData, Future<void> Function()?)> tools(
          MixCopyMenu? copy, Object? groups, SendTapMenu? taps) =>
      [
        if (engine.offers('mix_copy')) (
          'Copy mix',
          Icons.copy_outlined,
          copy != null &&
                  copy.destinations.isNotEmpty &&
                  store.mixCopyCurrent(copy)
              ? () async {
                  if (store.mixCopyCurrent(copy)) {
                    await showMixCopy(context, store, copy);
                  }
                }
              : null
        ),
        if (engine.offers('monitor_presets')) (
          'Presets',
          Icons.bookmarks_outlined,
          copy != null && store.monitorPresetsCurrent(copy)
              ? () async {
                  if (store.monitorPresetsCurrent(copy)) {
                    await showMonitorPresets(context, store, copy);
                  }
                }
              : null
        ),
        if (engine.offers(
            store.sendsOnFaders ? 'monitor_groups' : 'local_groups')) (
          'Groups',
          Icons.groups_outlined,
          groups is LocalGroupMenu && store.localGroupsCurrent(groups)
              ? () => showLocalGroups(context, store, groups)
              : groups is MonitorGroupMenu && store.monitorGroupsCurrent(groups)
                  ? () => showMonitorGroups(context, controller, groups)
                  : null
        ),
        if (engine.offers('send_taps')) (
          'Tap points',
          Icons.call_split,
          taps != null && store.sendTapsCurrent(taps)
              ? () => showSendTaps(context, store, taps)
              : null
        ),
        if (engine.offers('mix_draft')) (
          'Mix draft',
          Icons.edit_note_outlined,
          store.masterProcessingTarget == 'main' &&
                  (store.mixDraft.value.canPull ||
                      store.mixDraft.value.draft != null)
              ? () async {
                  if (store.masterProcessingTarget != 'main') return;
                  controller.midi.disarm();
                  await showMixDraft(context, store);
                }
              : null
        ),
        if (store.gainFadersOffered) (
          'Gain',
          Icons.mic_none,
          store.gainFadersAvailable
              ? () => showGainFaders(context, controller)
              : null
        ),
      ];

  final open = await showAnchoredPopover<Future<void> Function()>(
      context,
      (_) => ListenableBuilder(
          listenable: Listenable.merge([controller, store.mixDraft]),
          builder: (panel, _) => FutureBuilder<MixCopyMenu?>(
              future: copyMenu,
              builder: (_, copy) => FutureBuilder<Object?>(
                  future: groupMenu,
                  builder: (_, groups) => FutureBuilder<SendTapMenu?>(
                      future: tapMenu,
                      builder: (_, taps) => SingleChildScrollView(
                              child: Padding(
                            padding: const EdgeInsets.all(AppDesign.spaceSm),
                            child: Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  ConsoleText(controller.master.name,
                                      role: ConsoleTextRole.sectionTitle,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis),
                                  const SizedBox(height: AppDesign.spaceSm),
                                  for (final (label, icon, action)
                                      in store.connectionEpoch == epoch
                                          ? tools(copy.data, groups.data,
                                              taps.data)
                                          : tools(null, null, null))
                                    Semantics(
                                        hint: action == null
                                            ? 'Not for this mix'
                                            : null,
                                        child: Padding(
                                            padding: const EdgeInsets.only(
                                                bottom: AppDesign.spaceXs),
                                            child: ConsoleNavigationTile(
                                                label: label,
                                                leading: Icon(icon),
                                                showChevron: false,
                                                onTap: action == null
                                                    ? null
                                                    : () => Navigator.pop(
                                                        panel, action)))),
                                ]),
                          )))))),
      width: 222);
  if (open != null && context.mounted && store.connectionEpoch == epoch) {
    await open();
  }
  final copy = await copyMenu;
  if (copy != null) store.closeMixCopy(copy);
}

Future<void> showMixerBuses(
    BuildContext context, MixerController controller) async {
  final store = controller.store;
  final epoch = store.connectionEpoch;
  final wide = store.busRows.length > 5;
  Future<void> Function()? tool;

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
            return ConsoleButton(
                key: const ValueKey('gain-faders'),
                padding: ConsoleButtonPadding.tight,
                leading: Icon(Icons.mic_none, size: 18, color: palette.phantom),
                label: 'Gain',
                onPressed: () {
                  tool = () => showGainFaders(context, controller);
                  Navigator.pop(panel);
                });
          }
          final row = rows[index];
          final color = row.active ? palette.accent : palette.text;
          final button = Semantics(
              key: ValueKey(row.id),
              selected: row.active,
              label: row.remembered == null
                  ? row.sub
                  : '${row.sub}, name from last time',
              child: ConsoleButton(
                  label: row.remembered ?? row.name,
                  labelOpacity: row.remembered == null
                      ? 1
                      : AppDesign.lastKnownOpacity,
                  selected: row.active,
                  alignment: MainAxisAlignment.start,
                  padding: ConsoleButtonPadding.tight,
                  trailing: Row(mainAxisSize: MainAxisSize.min, children: [
                    if (row.insert)
                      Icon(Icons.swap_horiz, color: palette.amber, size: 17,
                          semanticLabel: 'Insert'),
                    if (row.muted)
                      Icon(Icons.volume_off_outlined, color: palette.readable(palette.mute), size: 17),
                    if (row.active) Icon(Icons.check, size: 18, color: color),
                  ]),
                  onPressed: () => Navigator.pop(panel, row.id)));
          if (!row.active || !hasMixTools(controller)) return button;
          return Row(children: [
            Expanded(child: button),
            ConsoleIconButton(
                label: 'Mix tools',
                onPressed: () {
                  tool = () => showMixTools(context, controller);
                  Navigator.pop(panel);
                },
                child: Icon(Icons.more_horiz, size: 20, color: color)),
          ]);
        });
  }

  final selected = await showAnchoredPopover<String>(context,
      (_) => ListenableBuilder(listenable: controller, builder: mixGrid),
      width: wide ? 332 : 222);
  if (tool case final action?) {
    if (context.mounted && store.connectionEpoch == epoch) await action();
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
    final canPick = controller.store.busRows.length > 1 ||
        controller.store.gainFadersAvailable;
    final active = controller.store.sendsOnFaders;
    final action = canPick ? () => showMixerBuses(context, controller) : null;
    final reason = canPick
        ? null
        : controller.store.engine.clientPolicy != null
        ? 'Other mixes are not open to you'
        : 'No other mixes on this mixer';
    return Semantics(
        button: true,
        excludeSemantics: true,
        enabled: canPick,
        label: '${active ? 'Sends' : 'Mix'}, ${controller.store.masterName}',
        hint: reason,
        onTap: action,
        child: ConsoleReasonTap(reason: reason, child: LayoutBuilder(builder: (context, box) {
          final style = AppDesign.type(ConsoleButtonSize.compact.fontSize,
              weight: FontWeight.w600);
          final room = box.maxWidth - 2 * AppDesign.spaceSm;
          bool fits(String word, [double beside = 0]) =>
              consoleTextFits(context, word, style, room - beside);
          const arrow = 18.0;
          final word = active && fits('Sends') ? 'Sends' : 'Mix';
          if (PanelSection.of(context)) {
            final p = ConsolePalette.of(context);
            final ink = active ? p.onAccent : p.mutedText;
            return ConsoleKeyBody(
                onPressed: action,
                flat: BorderRadius.zero,
                skin: RubberKeySkin(
                    fill: active ? p.accentFill : p.well,
                    text: ink,
                    highlight: p.keyHighlight),
                height: box.maxHeight,
                textStyle: style,
                child: Row(mainAxisSize: MainAxisSize.min, children: [
                  Text(word),
                  if (fits(word, arrow))
                    Icon(Icons.expand_more, size: arrow, color: ink),
                ]));
          }
          return ConsoleButton(
              label: word,
              selected: active,
              padding: ConsoleButtonPadding.tight,
              // The word says more than the arrow where only one of them fits.
              trailing: canPick && fits(word, arrow + AppDesign.spaceSm)
                  ? const Icon(Icons.expand_more, size: arrow)
                  : null,
              onPressed: action);
        })));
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
  await reviewMixerAction(context, review);
}

/// What a tap on a mute group does, with the question some mixers need first.
VoidCallback? mixerGroupAction(BuildContext context, MixerMuteGroup state) {
  final review = state.review;
  return review == null ? state.toggle : () => reviewMixerAction(context, review);
}

/// Whether it was confirmed.
Future<bool> reviewMixerAction(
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
  if (!context.mounted || approved != true) return false;
  review.confirm();
  return true;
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
    onPressed: mixerGroupAction(context, state),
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
