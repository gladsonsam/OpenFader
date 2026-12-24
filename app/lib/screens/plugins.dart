import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/live_inserts.dart';
import '../core/plugin_access.dart';
import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_add.dart';
import 'plugins_chain.dart';
import 'plugins_parts.dart';

/// Every channel of a recording, or every input, and the plugins of the chosen
/// one beside the list. Where there is no room for both, one after the other.
class PluginsView extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  final PluginPlace place;
  final VoidCallback onClose;
  const PluginsView({
    super.key,
    required this.store,
    required this.target,
    required this.place,
    required this.onClose,
  });

  @override
  State<PluginsView> createState() => _PluginsViewState();
}

class _PluginsViewState extends State<PluginsView> {
  final _scroll = ScrollController();

  /// The height of the list, to see when it gets smaller.
  double _area = 0;
  PluginStore get store => widget.store;
  PluginPlace get place => widget.place;

  @override
  void initState() {
    super.initState();
    place
      ..step = _step
      ..channel.addListener(_showLater);
  }

  @override
  void dispose() {
    place
      ..step = null
      ..channel.removeListener(_showLater);
    _scroll.dispose();
    super.dispose();
  }

  void _step(int by) {
    final rows = _rows;
    if (rows.isEmpty) return;
    final at = rows.indexOf(_shown ?? rows.first) + by;
    place.channel.value = rows[at.clamp(0, rows.length - 1)];
  }

  void _showLater() =>
      WidgetsBinding.instance.addPostFrameCallback((_) => _show());

  /// Brings the chosen row into view.
  void _show() {
    if (!mounted || !_scroll.hasClients) return;
    final row = _rows.indexOf(_shown ?? 0);
    if (row < 0) return;
    final height = PluginRow.heightOf(context) + 1;
    final area = _scroll.position.viewportDimension;
    final to = math.max(
      math.min(_scroll.offset, row * height),
      (row + 1) * height - area,
    );
    if (to != _scroll.offset) {
      _scroll.jumpTo(to.clamp(0.0, _scroll.position.maxScrollExtent));
    }
  }

  Future<void> _copy() async {
    final from = await showConsoleSelection<PluginScope>(
      context,
      title: 'Copy plugins from',
      message: 'They replace all plugins here.',
      options: [
        for (final (scope, name) in widget.target.others)
          if (_filled(scope)) ConsoleSelectionOption(label: name, value: scope),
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
          ? 'One channel is not here. Its plugins were left out.'
          : '$left channels are not here. Their plugins were left out.',
    );
  }

  /// Whether there is something to copy. An older host does not tell.
  bool _filled(PluginScope scope) => switch (store.rack.racks) {
    null => true,
    final racks => racks[scope]?.isNotEmpty == true,
  };

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(AppDesign.spaceMd),
    child: LayoutBuilder(
      builder: (context, box) {
        final both =
            box.maxWidth >=
            MediaQuery.textScalerOf(context).scale(AppDesign.phoneBreakpoint);
        place.narrow = !both;
        return ConsoleSections(
          children: [
            _head(),
            Expanded(
              child: PluginScopeGate(
                store: store,
                target: widget.target,
                builder: (_) => ListenableBuilder(
                  listenable: Listenable.merge([
                    store,
                    store.inserts,
                    place.channel,
                    place.opened,
                  ]),
                  builder: (context, _) => both
                      ? _both()
                      : place.opened.value
                      ? _chain()
                      : _channels(chosen: false),
                ),
              ),
            ),
          ],
        );
      },
    ),
  );

  Widget _head() => Padding(
    padding: const EdgeInsets.symmetric(
      horizontal: AppDesign.spaceXs,
      vertical: AppDesign.spaceXs,
    ),
    child: Row(
      children: [
        ConsoleIconButton(
          label: 'Back',
          onPressed: () {
            if (!place.back()) widget.onClose();
          },
          child: const Icon(Icons.arrow_back),
        ),
        const SizedBox(width: AppDesign.spaceXs),
        Expanded(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Semantics(
                header: true,
                child: ConsoleText(
                  widget.target.scope.take == null
                      ? 'Input plugins'
                      : 'Take plugins',
                  role: ConsoleTextRole.sectionTitle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              ListenableBuilder(
                listenable: Listenable.merge([store, store.load]),
                builder: (context, _) => PluginNote(
                  warning: store.problem ?? store.rack.problem,
                  detail: store.rack.chains.isEmpty
                      ? null
                      : '${(store.load.value * 100).round()}% load',
                ),
              ),
            ],
          ),
        ),
        ...PluginHistoryKey.both(store),
        ListenableBuilder(
          listenable: store,
          builder: (context, _) => ConsoleMoreKey(
            label: 'More for all plugins',
            actions: [
              if (widget.target.others.any((other) => _filled(other.$1)))
                ConsoleMoreAction(
                  'Copy from another take…',
                  Icons.copy_all_outlined,
                  (_) => _copy(),
                ),
              ConsoleMoreAction(
                'Installed plugins',
                Icons.extension_outlined,
                (_) => showPluginCatalog(context, store),
              ),
            ],
          ),
        ),
      ],
    ),
  );

  Widget _both() => Row(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Expanded(flex: 4, child: _channels(chosen: true)),
      ColoredBox(
        color: ConsolePalette.of(context).line,
        child: const SizedBox(width: 1),
      ),
      Expanded(flex: 5, child: _chain()),
    ],
  );

  Widget _chain() => switch (_shown) {
    final channel? => PluginChainEditor(
      key: ValueKey((widget.target.scope, channel)),
      store: store,
      target: widget.target,
      channel: channel,
    ),
    null => const SizedBox.shrink(),
  };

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
    final channel = place.channel.value;
    final first = store.rack.chainOn(channel)?.channels.first ?? channel;
    return rows.contains(first) ? first : rows.firstOrNull;
  }

  Widget _channels({required bool chosen}) {
    final rows = _rows;
    if (rows.isEmpty) {
      return const ConsoleStatus(
        label: 'No channels here',
        icon: Icons.extension_outlined,
        framed: false,
      );
    }
    final shown = chosen ? _shown : null;
    // It has just come, at its top.
    if (!_scroll.hasClients) _showLater();
    return ConsoleMoreBelow(
      surface: ConsolePalette.of(context).well,
      child: LayoutBuilder(
        builder: (context, box) {
          if (box.maxHeight < _area) _showLater();
          _area = box.maxHeight;
          return _list(rows, shown);
        },
      ),
    );
  }

  Widget _list(List<int> rows, int? shown) => ListView.builder(
    controller: _scroll,
    itemExtent: PluginRow.heightOf(context) + 1,
    itemCount: rows.length,
    itemBuilder: (context, index) {
      final channel = rows[index];
      return Column(
        key: ValueKey(channel),
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Expanded(
            child: _ChannelRow(
              target: widget.target,
              channel: channel,
              chain: store.rack.chainOn(channel),
              inserts: widget.target.scope.take == null
                  ? store.inserts.state
                  : null,
              selected: channel == shown,
              onTap: () => place.open(channel),
              menu: () => chainActions(
                this.context,
                store,
                widget.target,
                channel,
                withSwitch: true,
              ),
            ),
          ),
          const ConsoleSectionLine(),
        ],
      );
    },
  );
}

/// A channel on one line: its name, and what is on it.
class _ChannelRow extends StatelessWidget {
  final PluginTarget target;
  final int channel;
  final PluginChain? chain;
  final LiveInsertState? inserts;
  final bool selected;
  final VoidCallback onTap;
  final List<ConsoleMoreAction> Function() menu;
  const _ChannelRow({
    required this.target,
    required this.channel,
    required this.chain,
    required this.inserts,
    required this.selected,
    required this.onTap,
    required this.menu,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final chain = this.chain;
    final channels = chain?.channels ?? [channel];
    final name = channels.map(target.nameOf).join(' and ');
    final number = channels.map((channel) => channel + 1).join('+');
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
    final plugins = chain?.slots.map((slot) => slot.plugin.name).join(', ');
    final value =
        mark ??
        (outputs.isNotEmpty
            ? 'To output ${outputs.join('+')}'
            : chain != null && !chain.on && chain.slots.isNotEmpty
            ? 'Off'
            : plugins ?? '');
    final icon = mark != null
        ? Icons.warning_amber_outlined
        : outputs.isNotEmpty
        ? Icons.volume_up_outlined
        : null;
    return Semantics(
      button: true,
      selected: selected,
      label: [
        '$number, $name',
        if (value.isNotEmpty) value,
        if (value != plugins && plugins != null && plugins.isNotEmpty) plugins,
      ].join('. '),
      excludeSemantics: true,
      onTap: onTap,
      onLongPress: () => showConsoleMore(context, menu()),
      child: PluginRow(
        selected: selected,
        onTap: onTap,
        menu: menu,
        child: LayoutBuilder(
          builder: (context, box) => Row(
            spacing: AppDesign.spaceSm,
            children: [
              SizedBox(
                // Room for a pair such as 31+32.
                width: MediaQuery.textScalerOf(context)
                    .scale(AppDesign.touchTarget),
                child: ConsoleText(
                  number,
                  tone: ConsoleTextTone.subtle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              Expanded(
                child: ConsoleText(
                  name,
                  weight: FontWeight.w600,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (icon != null)
                Icon(
                  icon,
                  size: AppDesign.removeIconSize,
                  color: mark != null ? p.amber : p.accent,
                ),
              if (value.isNotEmpty)
                ConstrainedBox(
                  constraints: BoxConstraints(maxWidth: box.maxWidth * .45),
                  child: ConsoleText(
                    value,
                    tone: mark != null
                        ? ConsoleTextTone.warning
                        : outputs.isNotEmpty
                        ? ConsoleTextTone.normal
                        : ConsoleTextTone.muted,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
