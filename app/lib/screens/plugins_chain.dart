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
    store: store,
    title: 'Plugins',
    detail: target.title,
    actions: PluginHistoryKey.both(store),
    child: PluginScopeGate(
      store: store,
      target: target,
      builder: (_) =>
          PluginChainEditor(store: store, target: target, channel: channel),
    ),
  ),
);

enum _SlotAction { parameters, presets, window, up, down, restart, remove }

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

  Future<void> _more(
    BuildContext anchor,
    List<PluginSlot> slots,
    int index, {
    required bool roomy,
  }) async {
    final slot = slots[index];
    PopupMenuItem<_SlotAction> item(_SlotAction action, String label) =>
        PopupMenuItem(value: action, child: Text(label));
    final action = await showAnchoredMenu(anchor, [
      if (!slot.missing) ...[
        item(_SlotAction.parameters, 'Parameters'),
        item(_SlotAction.presets, 'Presets'),
      ],
      if (!roomy && slot.hasWindow && store.local)
        item(
          _SlotAction.window,
          slot.windowOpen ? 'Close window' : 'Open window',
        ),
      if (index > 0) item(_SlotAction.up, 'Move up'),
      if (index < slots.length - 1) item(_SlotAction.down, 'Move down'),
      if (!slot.missing) item(_SlotAction.restart, 'Restart'),
      item(_SlotAction.remove, 'Remove'),
    ]);
    if (!mounted || action == null) return;
    switch (action) {
      case _SlotAction.parameters:
        await showPluginParameters(context, store, slot, _place);
      case _SlotAction.presets:
        await showPluginPresets(context, store, slot);
      case _SlotAction.window:
        await _change(() => store.setWindow(slot.id, !slot.windowOpen));
      case _SlotAction.up:
        await _move(slots, index, index - 1);
      case _SlotAction.down:
        await _move(slots, index, index + 1);
      case _SlotAction.restart:
        await _change(() => store.restart(slot.id));
      case _SlotAction.remove:
        await _change(() => store.remove(slot.id));
    }
  }

  PluginChain? get _chain => store.rack.chainOn(widget.channel);

  /// The channel, or both of a pair, by name.
  String get _place => [
    for (final channel in _chain?.channels ?? [widget.channel])
      widget.target.nameOf(channel),
  ].join(' and ');

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([store, store.inserts]),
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
      final live = widget.target.scope.take == null
          ? store.inserts.state
          : null;
      final page = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (live != null)
            LiveInsertPanel(
              store: store,
              target: widget.target,
              inputs: inputs,
            ),
          Expanded(
            child: PluginSurface(
              top: _head(chain),
              foot: _keys(chain),
              child: slots.isEmpty
                  ? const ConsoleStatus(
                      label: 'No plugins on this channel',
                      icon: Icons.extension_outlined,
                      framed: false,
                    )
                  : LayoutBuilder(
                      builder: (context, box) => _list(
                        chain!,
                        slots,
                        roomy: box.maxWidth >= AppDesign.narrowBreakpoint,
                      ),
                    ),
            ),
          ),
        ],
      );
      // Where all of it does not fit, the page scrolls as a whole.
      final least =
          AppDesign.touchTarget * 7 +
          (live == null
              ? 0
              : LiveInsertPanel.heightOf(context, inputs.length) +
                    AppDesign.spaceMd);
      return LayoutBuilder(
        builder: (context, box) => box.maxHeight >= least
            ? page
            : SingleChildScrollView(
                child: SizedBox(height: least, child: page),
              ),
      );
    },
  );

  String _note(PluginChain? chain) {
    final channels = chain?.channels ?? [widget.channel];
    final numbers = channels.map((channel) => channel + 1).join(' and ');
    return [
      '${channels.length > 1 ? 'Channels' : 'Channel'} $numbers',
      if (chain != null && chain.slots.isNotEmpty) ...[
        if (chain.state == PluginChainState.starting) 'starting',
        pluginDelay(chain.delayMs),
        pluginLoad(chain.load),
      ],
    ].join(', ');
  }

  /// What is wrong, and the way to try again, take the place of the numbers.
  Widget _head(PluginChain? chain) {
    final stopped = chain?.state == PluginChainState.replaced;
    final slot = chain?.slots.where((slot) => !slot.missing).firstOrNull;
    final warning = stopped
        ? [
            'Plugins stopped. This channel plays without them, at the last '
                'level.',
            ?chain?.error,
          ].join(' ')
        : chain?.error;
    return PluginHead(
      title: _place,
      detail: _note(chain),
      warning: warning,
      keys: [
        if (warning != null && slot != null)
          ConsoleKey(
            label: 'Restart',
            semanticLabel: 'Restart the plugins on $_place',
            onPressed: () => _change(() => store.restart(slot.id)),
          ),
        if (chain != null)
          ConsoleSwitch(
            label: 'Use all plugins on $_place',
            value: chain.on,
            onChanged: (on) => _change(() => store.setChainOn(chain.id, on)),
          ),
      ],
    );
  }

  Widget _list(
    PluginChain chain,
    List<PluginSlot> slots, {
    required bool roomy,
  }) => ReorderableListView.builder(
    buildDefaultDragHandles: false,
    itemCount: slots.length,
    onReorderItem: (from, to) => _move(slots, from, to),
    itemBuilder: (context, index) {
      final slot = slots[index];
      final name = slot.plugin.name;
      final trouble = slot.missing || slot.error != null;
      void open() => showPluginParameters(context, store, slot, _place);
      final row = PluginRow(
        child: Row(
          children: [
            if (slots.length > 1)
              ReorderableDragStartListener(
                index: index,
                enabled: _order == null,
                child: Semantics(
                  label: 'Drag to move $name',
                  child: const MouseRegion(
                    cursor: SystemMouseCursors.grab,
                    child: SizedBox.square(
                      dimension: AppDesign.touchTarget,
                      child: Icon(Icons.drag_handle),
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
              child: MergeSemantics(
                child: Semantics(
                  button: !slot.missing,
                  child: InkWell(
                    onTap: slot.missing ? null : open,
                    borderRadius: AppDesign.actionCorners,
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(
                        minHeight: AppDesign.touchTarget,
                      ),
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: PluginTitle(
                          title: name,
                          role: ConsoleTextRole.controlLabel,
                          detail: _facts(chain, slot),
                          tone: trouble
                              ? ConsoleTextTone.warning
                              : ConsoleTextTone.muted,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
            if (roomy && slot.mayHaveWindow && store.local) ...[
              const SizedBox(width: AppDesign.spaceSm),
              ConsoleKey(
                label: 'Window',
                semanticLabel: 'Window of $name',
                icon: Icons.open_in_new,
                toggle: true,
                outlined: true,
                horizontalPadding: AppDesign.spaceSm,
                on: slot.windowOpen,
                onPressed: !slot.hasWindow
                    ? null
                    : () => _change(
                        () => store.setWindow(slot.id, !slot.windowOpen),
                      ),
                unavailableReason: 'This plugin is not running yet.',
              ),
            ],
            const SizedBox(width: AppDesign.spaceSm),
            Builder(
              builder: (anchor) => ConsoleKey(
                label: 'More',
                semanticLabel: 'More for $name',
                horizontalPadding: AppDesign.spaceSm,
                onPressed: () => _more(anchor, slots, index, roomy: roomy),
              ),
            ),
          ],
        ),
      );
      return Column(
        key: ValueKey(slot.id),
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [if (index > 0) const ConsoleSectionLine(), row],
      );
    },
  );

  static String _facts(PluginChain chain, PluginSlot slot) {
    if (slot.missing) return 'Not installed. Its settings are kept.';
    if (slot.error case final error?) return error;
    if (!slot.loaded) {
      return chain.on ? 'Loading, ${slot.plugin.detail}' : slot.plugin.detail;
    }
    return '${pluginDelay(chain.delayOf(slot))}, ${slot.plugin.detail}';
  }

  Widget _keys(PluginChain? chain) {
    final first = chain?.channels.first ?? widget.channel;
    final paired = chain?.paired == true;
    return ConsoleKeys(
      children: [
        ConsoleKey(
          label: 'Add plugin',
          icon: Icons.add,
          expand: true,
          onPressed: () => showPluginCatalog(
            context,
            store,
            channel: widget.channel,
            place: _place,
          ),
        ),
        ConsoleKey(
          label: 'Channel presets',
          expand: true,
          onPressed: () => showChainPresets(
            context,
            store,
            channel: widget.channel,
            name: _place,
          ),
        ),
        if (paired || first + 1 < widget.target.channels)
          ConsoleKey(
            label: paired ? 'Paired' : 'Pair with ${first + 2}',
            semanticLabel: 'Pair channels ${first + 1} and ${first + 2}',
            icon: Icons.link,
            expand: true,
            toggle: true,
            outlined: true,
            on: paired,
            onPressed: () => _change(() => store.pair(first, !paired)),
          ),
      ],
    );
  }
}
