import 'package:material_ui/material_ui.dart';

import '../core/live_inserts.dart';
import '../core/plugin_access.dart';
import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_add.dart';
import 'plugins_chain.dart';
import 'plugins_parts.dart';

/// Every channel of a recording, or every input, with its plugins. Where
/// there is room the chosen channel is open beside the list.
class PluginsView extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  const PluginsView({super.key, required this.store, required this.target});

  @override
  State<PluginsView> createState() => _PluginsViewState();
}

enum _RackAction { copy, catalog }

class _PluginsViewState extends State<PluginsView> {
  int _channel = 0;
  PluginStore get store => widget.store;

  Future<void> _copy() async {
    final from = await showConsoleSelection<PluginScope>(
      context,
      title: 'Copy plugins from',
      message: 'They replace all plugins here. You can undo it.',
      options: [
        for (final (scope, name) in widget.target.others)
          ConsoleSelectionOption(label: name, value: scope),
      ],
    );
    if (from == null || !mounted) return;
    var left = 0;
    final done = await changePlugins(
      context,
      () async => left = await store.copyFrom(from),
    );
    if (!done || left == 0 || !mounted) return;
    showConsoleFeedback(
      context,
      left == 1
          ? 'One channel is not here, so its plugins were left out.'
          : '$left channels are not here, so their plugins were left out.',
    );
  }

  Future<void> _more(BuildContext anchor) async {
    final action = await showAnchoredMenu(anchor, [
      if (widget.target.others.isNotEmpty)
        const PopupMenuItem(
          value: _RackAction.copy,
          child: Text('Copy from a take…'),
        ),
      const PopupMenuItem(
        value: _RackAction.catalog,
        child: Text('Installed plugins'),
      ),
    ]);
    if (!mounted || action == null) return;
    switch (action) {
      case _RackAction.copy:
        await _copy();
      case _RackAction.catalog:
        await showPluginCatalog(context, store);
    }
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(AppDesign.spaceMd),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        // The shell has the bar over this page.
        LiveInsertNote(inserts: store.inserts),
        Expanded(
          child: PluginScopeGate(
            store: store,
            target: widget.target,
            builder: (_) => LayoutBuilder(
              builder: (context, box) {
                // Who may only look has nothing to open.
                final wide =
                    store.mayChange &&
                    box.maxWidth >= AppDesign.settingsSidebarBreakpoint;
                return ListenableBuilder(
                  listenable: Listenable.merge([store, store.inserts]),
                  builder: (context, _) => Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      _head(),
                      const SizedBox(height: AppDesign.spaceSm),
                      Expanded(child: wide ? _both() : _channels(wide: false)),
                    ],
                  ),
                );
              },
            ),
          ),
        ),
      ],
    ),
  );

  Widget _head() {
    final rack = store.rack;
    return LayoutBuilder(
      builder: (context, box) {
        final title = PluginTitle(
          title: widget.target.title,
          detail: rack.chains.isEmpty
              ? 'No plugins yet'
              : 'Added delay ${rack.delayMs < .05 ? '0' : rack.delayMs.toStringAsFixed(1)} ms, '
                    '${pluginLoad(rack.load)}',
        );
        if (!store.mayChange) return title;
        final keys = Row(
          mainAxisSize: MainAxisSize.min,
          spacing: AppDesign.spaceSm,
          children: [
            Flexible(child: PluginHistoryKeys(store: store)),
            Builder(
              builder: (anchor) => ConsoleIconButton(
                label: 'More for all plugins',
                filled: true,
                onPressed: () => _more(anchor),
                child: const Icon(Icons.more_vert),
              ),
            ),
          ],
        );
        return box.maxWidth < AppDesign.phoneBreakpoint
            ? Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: AppDesign.spaceXs,
                children: [title, keys],
              )
            : Row(
                spacing: AppDesign.spaceMd,
                children: [
                  Expanded(child: title),
                  keys,
                ],
              );
      },
    );
  }

  Widget _both() {
    final channel = _shown;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        Expanded(flex: 4, child: _channels(wide: true)),
        Expanded(
          flex: 5,
          child: ConsolePanel(
            child: channel == null
                ? const SizedBox.expand()
                : PluginChainEditor(
                    key: ValueKey((widget.target.scope, channel)),
                    store: store,
                    target: widget.target,
                    channel: channel,
                  ),
          ),
        ),
      ],
    );
  }

  /// The first channel of each row. Plugins on a channel that is not there
  /// any more stay in the list.
  List<int> get _rows {
    final rows = <int>{
      for (var channel = 0; channel < widget.target.channels; channel++)
        store.rack.chainOn(channel)?.channels.first ?? channel,
      for (final chain in store.rack.chains) chain.channels.first,
    };
    return rows.toList()..sort();
  }

  /// The row that holds the chosen channel.
  int? get _shown {
    final rows = _rows;
    final first = store.rack.chainOn(_channel)?.channels.first ?? _channel;
    return rows.contains(first) ? first : rows.firstOrNull;
  }

  Widget _channels({required bool wide}) {
    final rows = _rows;
    if (rows.isEmpty) {
      return const ConsoleStatus(
        label: 'No channels here',
        icon: Icons.extension_outlined,
        framed: false,
      );
    }
    final shown = wide ? _shown : null;
    return ConsoleMoreBelow(
      surface: ConsolePalette.of(context).page,
      child: ListView.builder(
        itemCount: rows.length,
        itemBuilder: (context, index) {
          final channel = rows[index];
          return _ChannelRow(
            key: ValueKey(channel),
            target: widget.target,
            channel: channel,
            chain: store.rack.chainOn(channel),
            inserts: widget.target.scope.take == null
                ? store.inserts.state
                : null,
            selected: channel == shown,
            onTap: !store.mayChange
                ? null
                : () {
                    setState(() => _channel = channel);
                    if (!wide) {
                      showPluginChain(
                        this.context,
                        store,
                        widget.target,
                        channel,
                      );
                    }
                  },
          );
        },
      ),
    );
  }
}

class _ChannelRow extends StatelessWidget {
  final PluginTarget target;
  final int channel;
  final PluginChain? chain;
  final LiveInsertState? inserts;
  final bool selected;
  final VoidCallback? onTap;
  const _ChannelRow({
    super.key,
    required this.target,
    required this.channel,
    required this.chain,
    required this.inserts,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final chain = this.chain;
    final channels = chain?.channels ?? [channel];
    final name = channels.map(target.nameOf).join(' and ');
    final number = channels.map((channel) => channel + 1).join('+');
    final filled = chain != null && chain.slots.isNotEmpty;
    final live = [for (final channel in channels) ?inserts?.on(channel)];
    final outputs = [
      for (final insert in live)
        if (insert.on) insert.output + 1,
    ];
    final mark = live.any((insert) => !insert.on)
        ? 'Live insert ended'
        : chain == null
        ? null
        : pluginMark(chain);
    final plugins = [
      if (mark != null)
        mark
      else if (chain != null && !chain.on)
        'Off'
      else if (chain?.state == PluginChainState.starting)
        'Starting',
      if (filled)
        chain.slots.map((slot) => slot.plugin.name).join(', ')
      else
        'No plugins',
    ].join(': ');
    final detail = outputs.isEmpty
        ? plugins
        : 'Live on output ${outputs.join(' and ')}. $plugins';
    final delay = filled ? pluginDelay(chain.delayMs) : null;
    final load = filled ? pluginLoad(chain.load) : null;
    final tone = mark == null ? ConsoleTextTone.muted : ConsoleTextTone.warning;
    return Semantics(
      button: onTap != null,
      selected: selected,
      label: ['$number, $name', detail, ?delay, ?load].join('. '),
      excludeSemantics: true,
      onTap: onTap,
      child: PluginRow(
        selected: selected,
        onTap: onTap,
        child: Row(
          spacing: AppDesign.spaceMd,
          children: [
            SizedBox(
              width: AppDesign.touchTarget,
              child: ConsoleText(
                number,
                role: ConsoleTextRole.compactParameterValue,
                tone: ConsoleTextTone.muted,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            Expanded(
              child: PluginTitle(
                title: name,
                detail: detail,
                role: ConsoleTextRole.controlLabel,
                tone: tone,
              ),
            ),
            if (mark != null)
              Icon(
                Icons.warning_amber_outlined,
                size: AppDesign.iconSize,
                color: consoleTextColor(context, tone),
              ),
            if (delay != null && load != null)
              Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.end,
                children: [
                  ConsoleText(delay, maxLines: 1),
                  ConsoleText(
                    load,
                    role: ConsoleTextRole.caption,
                    tone: ConsoleTextTone.muted,
                    maxLines: 1,
                  ),
                ],
              ),
          ],
        ),
      ),
    );
  }
}
