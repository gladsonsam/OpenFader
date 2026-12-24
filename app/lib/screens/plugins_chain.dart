import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/plugin_access.dart';
import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'live_insert.dart';
import 'plugins_add.dart';
import 'plugins_parameters.dart';
import 'plugins_parts.dart';
import 'plugins_presets.dart';

/// The plugins of one channel, in a window of their own.
Future<void> showPluginChain(
  BuildContext context,
  PluginStore store,
  PluginTarget target,
  int channel,
) => showConsoleDialog<void>(
  context,
  builder: (_) => PluginDialog(
    title: 'Plugins',
    note: ListenableBuilder(
      listenable: store,
      builder: (context, _) => PluginNote(
        warning: store.problem ?? store.rack.problem,
        detail: target.title,
      ),
    ),
    icons: PluginHistoryKey.both(store),
    child: ConsoleSections(
      children: [
        Expanded(
          child: PluginScopeGate(
            store: store,
            target: target,
            builder: (_) => PluginChainEditor(
              store: store,
              target: target,
              channel: channel,
            ),
          ),
        ),
      ],
    ),
  ),
);

/// The channel, or both of a pair, by name.
String _placeOf(PluginStore store, PluginTarget target, int channel) => [
  for (final one in store.rack.chainOn(channel)?.channels ?? [channel])
    target.nameOf(one),
].join(' and ');

/// What can be done with all plugins of one channel. [withSwitch] is for a
/// place that has no switch for them.
List<ConsoleMoreAction> chainActions(
  BuildContext context,
  PluginStore store,
  PluginTarget target,
  int channel, {
  bool withSwitch = false,
}) {
  final chain = store.rack.chainOn(channel);
  final filled = chain != null && chain.slots.isNotEmpty;
  final first = chain?.channels.first ?? channel;
  final paired = chain?.paired == true;
  return [
    if (filled && withSwitch)
      ConsoleMoreAction(
        'Use plugins',
        Icons.power_settings_new,
        (_) =>
            changePlugins(context, () => store.setChainOn(chain.id, !chain.on)),
        on: chain.on,
      ),
    ConsoleMoreAction(
      'Presets',
      Icons.bookmark_border,
      (_) => showChainPresets(
        context,
        store,
        channel: channel,
        name: _placeOf(store, target, channel),
      ),
    ),
    // Hosts that tell where plugins are can copy them there.
    if (filled && store.rack.racks != null && target.channels > 1)
      ConsoleMoreAction(
        'Copy to…',
        Icons.copy_all_outlined,
        (_) => _copyChain(context, store, target, chain),
      ),
    if (paired || first + 1 < target.channels)
      ConsoleMoreAction(
        'Pair with ${paired ? chain!.channels.last + 1 : first + 2}',
        Icons.link,
        (_) => changePlugins(context, () => store.pair(first, !paired)),
        on: paired,
      ),
  ];
}

Future<void> _copyChain(
  BuildContext context,
  PluginStore store,
  PluginTarget target,
  PluginChain chain,
) async {
  final channels = await showConsoleDialog<List<int>>(
    context,
    builder: (_) => _CopyTo(store: store, target: target, chain: chain),
  );
  if (channels == null || channels.isEmpty || !context.mounted) return;
  await changePlugins(context, () => store.copyChain(chain.id, channels));
}

/// The channels that get a copy.
class _CopyTo extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  final PluginChain chain;
  const _CopyTo({
    required this.store,
    required this.target,
    required this.chain,
  });

  @override
  State<_CopyTo> createState() => _CopyToState();
}

class _CopyToState extends State<_CopyTo> {
  final _chosen = <int>{};

  @override
  Widget build(BuildContext context) {
    final rows = [
      for (var channel = 0; channel < widget.target.channels; channel++)
        if (!widget.chain.channels.contains(channel)) channel,
    ];
    return PluginDialog(
      title: 'Copy plugins to',
      note: PluginNote(
        detail:
            'From ${widget.chain.channels.map(widget.target.nameOf).join(' and ')}',
      ),
      keys: [
        ConsoleKey(
          label: 'Cancel',
          expand: true,
          onPressed: () => Navigator.pop(context),
        ),
        ConsoleKey(
          label: 'Copy',
          expand: true,
          onPressed: _chosen.isEmpty
              ? null
              : () => Navigator.pop(context, _chosen.toList()..sort()),
          unavailableReason: 'Choose a channel first.',
        ),
      ],
      child: ConsoleSections(
        children: [
          Expanded(
            child: PluginList(
              count: rows.length,
              row: (context, index) {
                final channel = rows[index];
                final filled =
                    widget.store.rack.chainOn(channel)?.slots.isNotEmpty ==
                    true;
                return ConsoleCheckRow(
                  label: '${channel + 1}  ${widget.target.nameOf(channel)}',
                  checked: _chosen.contains(channel),
                  onTap: () => setState(
                    () => _chosen.contains(channel)
                        ? _chosen.remove(channel)
                        : _chosen.add(channel),
                  ),
                  marks: [
                    if (filled && _chosen.contains(channel))
                      const ConsoleText(
                        'Replaces plugins',
                        role: ConsoleTextRole.smallLabel,
                        tone: ConsoleTextTone.muted,
                        maxLines: 1,
                      ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

/// The way of the sound through one channel: its plugins from top to bottom,
/// and for an input where it is heard live.
class PluginChainEditor extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  final int channel;
  const PluginChainEditor({
    super.key,
    required this.store,
    required this.target,
    required this.channel,
  });

  @override
  State<PluginChainEditor> createState() => _PluginChainEditorState();
}

class _PluginChainEditorState extends State<PluginChainEditor> {
  PluginStore get store => widget.store;

  /// Where a plugin was put down, until the host has answered.
  List<String>? _order;

  Future<bool> _change(Future<void> Function() change) =>
      changePlugins(context, change);

  Future<void> _move(List<PluginSlot> slots, int from, int to) async {
    if (from == to || _order != null) return;
    final order = [for (final slot in slots) slot.id];
    final id = order.removeAt(from);
    order.insert(to, id);
    setState(() => _order = order);
    await _change(() => store.move(id, to));
    if (mounted) setState(() => _order = null);
  }

  List<ConsoleMoreAction> _slotActions(
    PluginChain chain,
    List<PluginSlot> slots,
    int index,
  ) {
    final slot = slots[index];
    return [
      if (slot.missing)
        ConsoleMoreAction(
          'Look for plugin',
          Icons.search,
          (_) => _change(() => store.scan(again: true)),
        )
      else ...[
        ConsoleMoreAction(
          'Presets',
          Icons.bookmark_border,
          (_) => showPluginPresets(context, store, slot),
        ),
        if (chain.hangs(slot))
          ConsoleMoreAction(
            'Restart',
            Icons.refresh,
            (_) => _change(() => store.restart(slot.id)),
          ),
      ],
      if (index > 0)
        ConsoleMoreAction(
          'Move up',
          Icons.arrow_upward,
          (_) => _move(slots, index, index - 1),
        ),
      if (index < slots.length - 1)
        ConsoleMoreAction(
          'Move down',
          Icons.arrow_downward,
          (_) => _move(slots, index, index + 1),
        ),
      ConsoleMoreAction(
        'Remove',
        Icons.delete_outline,
        (_) => _change(() => store.remove(slot.id)),
        apart: true,
      ),
    ];
  }

  PluginChain? get _chain => store.rack.chainOn(widget.channel);
  String get _place => _placeOf(store, widget.target, widget.channel);
  bool get _live => widget.target.scope.take == null;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final chain = _chain;
      final order = _order;
      final slots = [...?chain?.slots];
      if (order != null) {
        slots.sort(
          (a, b) => order.indexOf(a.id).compareTo(order.indexOf(b.id)),
        );
      }
      final inputs = chain?.channels ?? [widget.channel];
      final page = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _head(chain),
          const ConsoleSectionLine(),
          Expanded(child: _list(chain, slots)),
          if (_live)
            LiveInsertLine(store: store, target: widget.target, inputs: inputs),
        ],
      );
      // Where all of it does not fit, the page scrolls as a whole.
      final least =
          AppDesign.touchTarget * 4 +
          (_live ? LiveInsertLine.heightOf(context) : 0);
      return LayoutBuilder(
        builder: (context, box) => box.maxHeight >= least
            ? page
            : SingleChildScrollView(
                child: SizedBox(height: least, child: page),
              ),
      );
    },
  );

  Widget _head(PluginChain? chain) {
    final stopped = chain?.state == PluginChainState.replaced;
    final slot = chain?.slots.where((slot) => !slot.missing).firstOrNull;
    final warning = stopped
        ? ['Plays without plugins.', ?chain?.error].join(' ')
        : chain?.error;
    final channels = (chain?.channels ?? [widget.channel]).map((c) => c + 1);
    final number = 'Channel ${channels.join(' and ')}';
    final facts = [
      if (number != _place) number,
      if (chain != null && chain.slots.isNotEmpty)
        if (!chain.on)
          'plugins off'
        else if (chain.state == PluginChainState.starting)
          'starting',
    ].join(', ');
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        AppDesign.spaceMd,
        AppDesign.spaceXs,
        AppDesign.spaceXs,
        AppDesign.spaceXs,
      ),
      child: Row(
        children: [
          Expanded(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ConsoleText(
                  _place,
                  role: ConsoleTextRole.controlLabel,
                  weight: FontWeight.w600,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                PluginNote(warning: warning, detail: facts),
              ],
            ),
          ),
          if (warning != null &&
              slot != null &&
              chain?.state != PluginChainState.starting) ...[
            const SizedBox(width: AppDesign.spaceSm),
            ConsoleKey(
              label: 'Restart',
              semanticLabel: 'Restart the plugins on $_place',
              horizontalPadding: AppDesign.spaceSm,
              onPressed: () => _change(() => store.restart(slot.id)),
            ),
          ],
          if (chain != null && chain.slots.isNotEmpty) ...[
            const SizedBox(width: AppDesign.spaceSm),
            ConsoleSwitch(
              label: 'Use all plugins on $_place',
              value: chain.on,
              onChanged: (on) => _change(() => store.setChainOn(chain.id, on)),
            ),
          ],
          ConsoleMoreKey(
            label: 'More for $_place',
            actions: chainActions(
              context,
              store,
              widget.target,
              widget.channel,
            ),
          ),
        ],
      ),
    );
  }

  Widget _list(PluginChain? chain, List<PluginSlot> slots) =>
      ReorderableListView.builder(
        buildDefaultDragHandles: false,
        itemCount: slots.length,
        onReorderItem: (from, to) => _move(slots, from, to),
        footer: _addRow(),
        itemBuilder: (context, index) => Column(
          key: ValueKey(slots[index].id),
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _slotRow(chain!, slots, index),
            const ConsoleSectionLine(),
          ],
        ),
      );

  Widget _slotRow(PluginChain chain, List<PluginSlot> slots, int index) {
    final slot = slots[index];
    final name = slot.plugin.name;
    final trouble = slot.missing || slot.error != null;
    void parameters() => showPluginParameters(context, store, slot, _place);
    return SizedBox(
      height: ConsoleSectionRow.twoLinesOf(context),
      child: PluginRow(
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
        onTap: slot.missing ? null : parameters,
        menu: () => _slotActions(chain, slots, index),
        child: Row(
          children: [
            // The place is kept, so a second plugin moves nothing.
            SizedBox.square(
              dimension: AppDesign.touchTarget,
              child: slots.length < 2
                  ? null
                  : ReorderableDragStartListener(
                      index: index,
                      enabled: _order == null,
                      child: Semantics(
                        label: 'Drag to move $name',
                        child: MouseRegion(
                          cursor: SystemMouseCursors.grab,
                          child: Icon(
                            Icons.drag_handle,
                            color: ConsolePalette.of(context).mutedText,
                          ),
                        ),
                      ),
                    ),
            ),
            ConsoleSwitch(
              label: 'Use $name',
              value: !slot.bypassed,
              onChanged: (on) => _change(() => store.setBypass(slot.id, !on)),
            ),
            const SizedBox(width: AppDesign.spaceSm),
            Expanded(
              child: PluginTitle(
                fixed: true,
                title: name,
                role: ConsoleTextRole.controlLabel,
                detail: _facts(chain, slot),
                tone: trouble ? ConsoleTextTone.warning : ConsoleTextTone.muted,
              ),
            ),
            if (slot.hasWindow)
              ConsoleIconButton(
                label: slot.windowOpen
                    ? 'Close the window of $name'
                    : 'Open the window of $name',
                selected: slot.windowOpen,
                onPressed: () =>
                    _change(() => store.setWindow(slot.id, !slot.windowOpen)),
                child: const Icon(Icons.open_in_new),
              )
            else if (slot.missing)
              const SizedBox(width: AppDesign.touchTarget)
            else
              ConsoleIconButton(
                label: 'Open the parameters of $name',
                onPressed: parameters,
                child: const Icon(Icons.tune),
              ),
            Builder(
              builder: (anchor) => ConsoleMoreKey(
                label: 'More for $name',
                actions: _slotActions(chain, slots, index),
              ),
            ),
          ],
        ),
      ),
    );
  }

  String _facts(PluginChain chain, PluginSlot slot) {
    if (slot.missing) return 'Not installed';
    if (slot.error case final error?) return error;
    // It can also wait for an answer in a window of its own.
    if (!slot.loaded && chain.on && chain.error == null) return 'Loading…';
    final vendor = slot.plugin.vendor;
    return vendor.isEmpty ? slot.plugin.formatLabel : vendor;
  }

  Widget _addRow() => Semantics(
    button: true,
    label: 'Add plugin to $_place',
    excludeSemantics: true,
    onTap: _add,
    child: PluginRow(
      onTap: _add,
      child: Row(
        spacing: AppDesign.spaceSm,
        children: [
          Icon(
            Icons.add,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).accent,
          ),
          const Expanded(
            child: ConsoleText(
              'Add plugin',
              role: ConsoleTextRole.controlLabel,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
    ),
  );

  void _add() => unawaited(
    showPluginCatalog(context, store, channel: widget.channel, place: _place),
  );
}
