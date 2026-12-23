import 'dart:async';
import 'dart:math' as math;

import '../../core/channel_name.dart' show ChannelNameTarget;
import '../../core/mix_copy.dart';
import '../../core/local_group.dart' show LocalGroupMenu;
import '../../core/monitor_group.dart';
import '../../core/plain_key.dart';
import '../../core/send_tap_batch.dart';
import '../../ui/console.dart';
import 'package:material_ui/material_ui.dart';
import '../controller.dart';
import 'gain_faders.dart';
import 'mix_copy.dart';
import 'mix_draft.dart';
import 'local_group.dart';
import 'monitor_group.dart';
import 'monitor_presets.dart';
import 'nameplate.dart' show PageMark, mixerMixColor;
import 'send_tap_batch.dart';
import '../store.dart';
import 'toggle.dart';

Future<void> showMixerLayout(BuildContext context, MixerController controller,
    ValueChanged<MixerDestination> onNavigate,
    {String? lockAction, VoidCallback? onLock}) async {
  final action = await showAnchoredMenu<VoidCallback>(context, [
    if (lockAction != null && onLock != null)
      PopupMenuItem(
          height: 48,
          value: onLock,
          child: Text(lockAction)),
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
                  color: ConsolePalette.of(context).accent, size: AppDesign.removeIconSize),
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
    if (controller.openMuteGroups.isNotEmpty)
      PopupMenuItem(
          height: 48,
          value: () => showMixerMuteGroups(context, controller),
          child: const Text('Mute groups')),
  ]);
  if (context.mounted) action?.call();
}

/// Whether the mixer has [tool] and the host lets this device use it. A
/// device with limits can only group what it is shown.
bool _offers(MixerController controller, String tool) =>
    controller.store.engine.offers(tool) &&
    (const {'monitor_groups', 'local_groups'}.contains(tool) ||
        controller.store.engine.clientPolicy?.allowsSharedChanges != false);

bool _offersGain(MixerController controller) =>
    controller.store.gainFadersOffered &&
    controller.store.engine.clientPolicy?.allowsChannels != false;

/// Whether the connected mixer has any of the tools for a mix, [gain] aside.
bool hasMixTools(MixerController controller, {bool gain = true}) =>
    gain && _offersGain(controller) ||
    const [
      'mix_copy',
      'monitor_presets',
      'monitor_groups',
      'local_groups',
      'send_taps',
      'mix_draft',
    ].any((tool) => _offers(controller, tool));

/// What can be done with the mix on the faders. A tool that is not for this
/// mix or this mixer is left out.
Future<void> showMixTools(
    BuildContext context, MixerController controller) async {
  // A second tap while the mix is read would open them twice.
  if (_readingTools.contains(controller)) return;
  _readingTools.add(controller);
  try {
    await _showMixTools(context, controller);
  } finally {
    _readingTools.remove(controller);
  }
}

final _readingTools = <MixerController>{};

Future<void> _showMixTools(
    BuildContext context, MixerController controller) async {
  final store = controller.store;
  final epoch = store.connectionEpoch;
  final copyMenu = store.inspectMixCopy();
  final Future<Object?> groupMenu = store.sendsOnFaders
      ? store.inspectMonitorGroups()
      : store.inspectLocalGroups();
  final tapMenu = store.inspectSendTaps();
  if (store.masterProcessingTarget == 'main') {
    unawaited(store.inspectMixDraft());
  }
  // Most mixers answer at once. The tools then open in their places.
  await Future.any<void>([
    Future.wait<void>([
      for (final menu in <Future<Object?>>[copyMenu, groupMenu, tapMenu])
        menu.then<void>((_) {}, onError: (_) {}),
    ]),
    Future<void>.delayed(const Duration(milliseconds: 300)),
  ]);
  _readingTools.remove(controller);
  if (!context.mounted || store.connectionEpoch != epoch) return;

  List<(String, IconData, Future<void> Function()?)> tools(
          MixCopyMenu? copy, Object? groups, SendTapMenu? taps) =>
      [
        if (_offers(controller, 'mix_copy')) (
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
        if (_offers(controller, 'monitor_presets')) (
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
        if (_offers(controller,
            store.sendsOnFaders ? 'monitor_groups' : 'local_groups')) (
          'Groups',
          Icons.groups_outlined,
          groups is LocalGroupMenu && store.localGroupsCurrent(groups)
              ? () => showLocalGroups(context, store, groups)
              : groups is MonitorGroupMenu && store.monitorGroupsCurrent(groups)
                  ? () => showMonitorGroups(context, controller, groups)
                  : null
        ),
        if (_offers(controller, 'send_taps') && store.sendsOnFaders) (
          'Tap points',
          Icons.call_split,
          taps != null &&
                  taps.editable.isNotEmpty &&
                  store.sendTapsCurrent(taps)
              ? () => showSendTaps(context, store, taps)
              : null
        ),
        if (_offers(controller, 'mix_draft') &&
            store.masterProcessingTarget == 'main') (
          'Mix draft',
          Icons.edit_note_outlined,
          store.masterProcessingTarget == 'main' &&
                  (store.mixDraft.value.canPull ||
                      store.mixDraft.value.draft != null)
              ? () async {
                  if (store.masterProcessingTarget != 'main') return;
                  controller.midi.release();
                  await showMixDraft(context, store);
                }
              : null
        ),
        if (_offersGain(controller) && store.gainFadersAvailable) (
          'Gain',
          Icons.mic_none,
          () => showGainFaders(context, controller)
        ),
      ];

  Widget panelOf(BuildContext panel, AsyncSnapshot<MixCopyMenu?> copy,
      AsyncSnapshot<Object?> groups, AsyncSnapshot<SendTapMenu?> taps) {
    // One that is still being read shows dimmed until it is known.
    final reading = store.connectionEpoch == epoch &&
        [copy, groups, taps]
            .any((menu) => menu.connectionState != ConnectionState.done);
    final shown = [
      if (store.connectionEpoch == epoch)
        for (final tool in tools(copy.data, groups.data, taps.data))
          if (tool.$3 != null || reading) tool,
    ];
    return SingleChildScrollView(
      padding: AppDesign.panelPadding,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ConsolePopoverTitle(controller.master.name),
          if (shown.isEmpty)
            const ConsoleText('No tools for this mix',
                tone: ConsoleTextTone.muted),
          ConsoleKeys(columns: 2, children: [
            for (final (label, icon, action) in shown)
              ConsoleKey(
                  expand: true,
                  label: label,
                  icon: icon,
                  height: AppDesign.controlHeight,
                  horizontalPadding: AppDesign.spaceSm,
                  unavailableReason: 'Reading the mix',
                  onPressed: action == null
                      ? null
                      : () => Navigator.pop(panel, action)),
          ]),
        ],
      ),
    );
  }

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
                      builder: (_, taps) =>
                          panelOf(panel, copy, groups, taps))))),
      width: AppDesign.touchTarget * 7 + AppDesign.spaceSm);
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
  final short = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
  Future<void> Function()? tool;

  void open(BuildContext panel, Future<void> Function() action) {
    tool = action;
    Navigator.pop(panel);
  }

  Widget mixes(BuildContext panel, Widget? _) {
    if (store.connectionEpoch != epoch || !controller.connected) {
      return const Padding(
          padding: AppDesign.panelPadding,
          child: ConsoleText('Mix unavailable'));
    }
    // Destinations can arrive separately after recovery. Keep taps attached
    // to their original destination if a row appears above the pointer.
    final rows = store.busRows;
    Widget toolKey(String label, IconData icon, VoidCallback onPressed) =>
        ConsoleKey(
            key: ValueKey(label),
            label: label,
            icon: icon,
            expand: true,
            height: short ? AppDesign.touchTarget : AppDesign.controlHeight,
            horizontalPadding: AppDesign.spaceSm,
            onPressed: onPressed);
    final tools = [
      if (store.gainFadersAvailable)
        toolKey('Gain', Icons.mic_none,
            () => open(panel, () => showGainFaders(context, controller))),
      if (hasMixTools(controller, gain: false))
        toolKey('Mix tools', Icons.more_horiz,
            () => open(panel, () => showMixTools(context, controller))),
    ];
    return Column(mainAxisSize: MainAxisSize.min, children: [
      Flexible(
          child: SingleChildScrollView(
              padding: AppDesign.panelPadding,
              child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final (index, kind) in [
                      for (final kind in MixKind.values)
                        if (rows.any((row) => row.kind == kind)) kind,
                    ].indexed) ...[
                      if (index > 0)
                        SizedBox(
                            height: short
                                ? AppDesign.spaceSm
                                : AppDesign.spaceMd),
                      _MixGroup(
                          key: ValueKey(kind),
                          controller: controller,
                          kind: kind,
                          short: short,
                          rows: [
                            for (final row in rows)
                              if (row.kind == kind) row,
                          ],
                          onPressed: (row) => Navigator.pop(panel, row.id)),
                    ],
                  ]))),
      // Not another mix.
      if (tools.isNotEmpty)
        Padding(
            padding: AppDesign.panelPadding.copyWith(top: 0),
            child: ConsoleKeys(columns: tools.length, children: tools)),
    ]);
  }

  final selected = await showAnchoredPopover<String>(label: 'Mixes', context,
      (_) => ListenableBuilder(listenable: controller, builder: mixes),
      width: short ? 600 : 372);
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

/// The mixes of one kind under its name, each a key of its own.
class _MixGroup extends StatelessWidget {
  final MixerController controller;
  final MixKind kind;
  final List<MixerBusRow> rows;

  /// The name of the kind stands before its keys, where height is short.
  final bool short;
  final ValueChanged<MixerBusRow> onPressed;
  const _MixGroup({
    super.key,
    required this.controller,
    required this.kind,
    required this.rows,
    required this.short,
    required this.onPressed,
  });

  static const _gap = AppDesign.spaceSm;

  static double _cell(double width, int columns) =>
      (width - (columns - 1) * _gap) / columns;

  /// As few rows as the names allow, and then as few columns.
  int _columns(BuildContext context, double width) {
    final style =
        AppDesign.type(AppDesign.body, weight: FontWeight.w600);
    final longest = rows.fold<double>(
        0,
        (most, row) => math.max(
            most,
            consoleTextWidth(context, row.remembered ?? row.name, style) +
                (row.muted || row.insert ? AppDesign.spaceXl : 0)));
    var best = 1;
    for (var n = 2; n <= rows.length; n++) {
      if (_cell(width, n) < AppDesign.touchTarget * 1.5 ||
          _cell(width, n) < longest + 2 * AppDesign.spaceMd) {
        break;
      }
      if ((rows.length / n).ceil() < (rows.length / best).ceil()) best = n;
    }
    return best;
  }

  Widget _keys() => LayoutBuilder(builder: (context, box) {
        final columns = _columns(context, box.maxWidth);
        final width = _cell(box.maxWidth, columns);
        return Wrap(spacing: _gap, runSpacing: _gap, children: [
          for (final row in rows)
            SizedBox(
                key: ValueKey(row.id),
                // A hair less, so that rounding never breaks a row.
                width: width - .01,
                height:
                    short ? AppDesign.touchTarget : AppDesign.controlHeight,
                child: MixKey(
                    controller: controller,
                    row: row,
                    height:
                        short ? AppDesign.touchTarget : AppDesign.controlHeight,
                    semanticLabel: '${row.remembered ?? row.name}, ${row.sub}',
                    onPressed: () => onPressed(row))),
        ]);
      });

  @override
  Widget build(BuildContext context) {
    if (kind == MixKind.main && rows.length == 1) return _keys();
    final heading = Semantics(
        header: true,
        child: ConsoleText(kind.label,
            role: ConsoleTextRole.body,
            tone: ConsoleTextTone.muted,
            maxLines: 1,
            overflow: TextOverflow.ellipsis));
    return short
        ? Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            SizedBox(
                width: AppDesign.touchTarget * 2,
                height: AppDesign.touchTarget,
                child: Align(alignment: Alignment.centerLeft, child: heading)),
            Expanded(child: _keys()),
          ])
        : Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceXs,
            children: [heading, _keys()]);
  }
}

/// A mix to choose. The open one has its color at the left and the brighter
/// name; no other key is filled for it.
class MixKey extends StatelessWidget {
  final MixerController controller;
  final MixerBusRow row;
  final VoidCallback onPressed;

  final double height;
  final String semanticLabel;
  const MixKey({
    super.key,
    required this.controller,
    required this.row,
    required this.onPressed,
    required this.height,
    required this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final name = ConsoleFitText([row.remembered ?? row.name],
        leastSize: AppDesign.smallLabel,
        wrap: true,
        textAlign: TextAlign.center,
        style:
            AppDesign.type(AppDesign.controlLabel, weight: FontWeight.w600));
    final shown = row.remembered == null
        ? name
        // Until the mixer sends its own.
        : Opacity(opacity: AppDesign.lastKnownOpacity, child: name);
    final key = ConsoleKey(
        label: row.name,
        semanticLabel: [
          semanticLabel,
          if (row.remembered != null) 'name from last time',
          if (row.muted && !semanticLabel.contains('muted')) 'muted',
          if (row.insert) 'insert',
        ].join(', '),
        width: double.infinity,
        height: height,
        horizontalPadding: AppDesign.spaceMd,
        foreground: row.active ? palette.text : palette.mutedText,
        glyph: !row.insert && !row.muted
            ? shown
            : Row(
                mainAxisSize: MainAxisSize.min,
                spacing: AppDesign.spaceXs,
                children: [
                    Flexible(child: shown),
                    if (row.insert)
                      Icon(Icons.swap_horiz,
                          color: palette.amber, size: AppDesign.removeIconSize),
                    if (row.muted)
                      Icon(Icons.volume_off_outlined,
                          color: palette.readable(palette.mute),
                          size: AppDesign.removeIconSize),
                  ]),
        onPressed: onPressed);
    return MergeSemantics(
        child: Semantics(
            selected: row.active,
            child: Stack(fit: StackFit.expand, children: [
              key,
              if (row.active)
                Positioned(
                    left: AppDesign.spaceXs,
                    top: 0,
                    bottom: 0,
                    child: IgnorePointer(
                        child: Center(
                            child: PageMark(
                                mixerMixColor(palette, controller, row.id),
                                height: AppDesign.spaceXl)))),
            ])));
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
            return Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const ConsolePopoverTitle('Mute groups'),
                ConsoleKeys(
                  columns: columns,
                  children: [
                    for (final g in controller.openMuteGroups)
                      _sheetGroup(context, controller, g),
                  ],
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
                        ConsoleText(!store.engine.capsReady || targets.isEmpty
                            ? 'Reading the groups'
                            : 'No groups to assign here')
                      else ...[
                        ConsoleSelect<String>(
                            label: 'Group',
                            expand: true,
                            maxWidth: double.infinity,
                            value: id,
                            options: [
                              for (final entry in choices.entries)
                                (entry.key, entry.value)
                            ],
                            onChanged: pending
                                ? null
                                : (value) => setState(() {
                                      selected = value;
                                      status = null;
                                    })),
                        const SizedBox(height: AppDesign.spaceSm),
                        Flexible(
                            child: SingleChildScrollView(
                                child: Column(children: [
                          for (final (name, target) in targets)
                            if (store
                                .assignmentsForChannel(target,
                                    includeUnknown: true)
                                .any((c) => c.id == id))
                              _member(store, name, target, id),
                        ]))),
                      ],
                      const SizedBox(height: AppDesign.spaceSm),
                      ConsoleStatusLine(status),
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

  Widget _member(
      MixerStore store, String name, ChannelNameTarget target, String id) {
    final p = ConsolePalette.of(context);
    final label = name.isEmpty
        ? plainKey(target.key)
        : name;
    final current = store.assignmentForChannel(target, id);
    final fixed = !pending && store.assignmentEditError(target, id) != null;
    return ConsolePreferenceRow(
        label: label,
        // Dimmed until the mixer has told whether it is in the group.
        foreground: current == null ? p.mutedText : null,
        trailing: SizedBox(
            height: AppDesign.touchTarget,
            child: current == null || fixed
                ? current == true
                    ? Icon(Icons.check,
                        size: AppDesign.iconSize,
                        color: p.accent,
                        semanticLabel: 'In this group')
                    : null
                : ConsoleToggle(
                    label: label,
                    value: current,
                    onChanged: pending
                        ? null
                        : (value) async {
                            setState(() {
                              pending = true;
                              status = null;
                            });
                            final result = await store.assignChannel(
                                target, id, value,
                                expected: current);
                            if (!mounted) return;
                            setState(() {
                              pending = false;
                              status = result.error;
                            });
                          })));
  }
}
