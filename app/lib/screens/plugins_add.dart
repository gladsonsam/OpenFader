import 'package:material_ui/material_ui.dart';

import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';

/// The plugins on this computer. With a [channel] one of them can be added to
/// it, [place] being its name; without one the list is only kept in order.
Future<void> showPluginCatalog(
  BuildContext context,
  PluginStore store, {
  int? channel,
  String? place,
}) => showConsoleDialog<void>(
  context,
  builder: (_) => _PluginCatalog(store: store, channel: channel, place: place),
);

class _PluginCatalog extends StatefulWidget {
  final PluginStore store;
  final int? channel;
  final String? place;
  const _PluginCatalog({required this.store, this.channel, this.place});

  @override
  State<_PluginCatalog> createState() => _PluginCatalogState();
}

class _PluginCatalogState extends State<_PluginCatalog> {
  List<PluginRef>? _plugins;
  String? _error;
  String _query = '';
  bool _showFailed = false;
  PluginRef? _adding;
  late bool _scanned = widget.store.rack.scan.running;

  @override
  void initState() {
    super.initState();
    widget.store
      ..watch(this)
      ..addListener(_follow);
    _read();
  }

  @override
  void dispose() {
    widget.store
      ..unwatch(this)
      ..removeListener(_follow);
    super.dispose();
  }

  /// The list is new when a search has ended.
  void _follow() {
    final running = widget.store.rack.scan.running;
    if (_scanned && !running) _read();
    _scanned = running;
  }

  Future<void> _read() async {
    try {
      final plugins = await widget.store.catalog();
      if (!mounted) return;
      setState(() {
        _error = null;
        _plugins = plugins;
      });
    } on PluginFailure catch (failure) {
      if (mounted) setState(() => _error = failure.message);
    }
  }

  void _scan({bool again = false}) =>
      changePlugins(context, () => widget.store.scan(again: again));

  Future<void> _add(int channel, PluginRef plugin) async {
    if (_adding != null) return;
    setState(() => _adding = plugin);
    final done = await changePlugins(
      context,
      () => widget.store.add(channel, plugin),
    );
    if (!mounted) return;
    setState(() => _adding = null);
    if (done) Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final scan = widget.store.rack.scan;
      final failed = _showFailed && scan.failed.isNotEmpty;
      return PluginDialog(
        title: widget.channel == null ? 'Installed plugins' : 'Add plugin',
        detail: widget.place,
        inserts: widget.store.inserts,
        actions: [
          if (widget.store.local)
            ConsoleKey(
              expand: true,
              label: failed ? 'Try again' : 'Look for plugins',
              icon: Icons.refresh,
              onPressed: scan.running ? null : () => _scan(again: failed),
              unavailableReason: 'OpenFader is looking for plugins.',
            ),
        ],
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (scan.running) ...[
              ConsoleSections(
                children: [
                  Padding(
                    padding: AppDesign.panelPadding,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      spacing: AppDesign.spaceXs,
                      children: [
                        ConsoleText(
                          scan.total > 0
                              ? 'Checking file ${scan.done} of ${scan.total}'
                              : 'Looking for plugins',
                          tone: ConsoleTextTone.muted,
                        ),
                        ConsoleProgressBar(
                          value: scan.total > 0
                              ? (scan.done / scan.total).clamp(0.0, 1.0)
                              : null,
                          label: 'Looking for plugins',
                        ),
                      ],
                    ),
                  ),
                ],
              ),
              const SizedBox(height: AppDesign.spaceMd),
            ],
            if (scan.failed.isNotEmpty) ...[
              ConsoleKeys(
                columns: 2,
                children: [
                  for (final (value, name) in [
                    (false, 'Plugins'),
                    (true, 'Failed ${scan.failed.length}'),
                  ])
                    ConsoleKey(
                      label: name,
                      expand: true,
                      toggle: true,
                      outlined: true,
                      on: value == failed,
                      onPressed: () => setState(() => _showFailed = value),
                    ),
                ],
              ),
              const SizedBox(height: AppDesign.spaceMd),
            ],
            Expanded(child: failed ? _failed(scan.failed) : _found(scan)),
          ],
        ),
      );
    },
  );

  Widget _found(PluginScan scan) {
    if (_error case final error?) {
      return ConsoleStatus(
        label: 'The list could not be read',
        detail: error,
        icon: Icons.warning_amber_outlined,
        framed: false,
        action: ConsoleKey(
          label: 'Read again',
          onPressed: () {
            setState(() {
              _error = null;
              _plugins = null;
            });
            _read();
          },
        ),
      );
    }
    final plugins = _plugins;
    if (plugins == null || plugins.isEmpty) {
      final waiting = plugins == null || scan.running;
      return ConsoleStatus(
        label: waiting ? 'Reading the list' : 'No plugins found yet',
        detail: waiting
            ? null
            : widget.store.local
            ? 'OpenFader looks in the usual folders for CLAP and VST3 effects.'
            : 'Look for plugins on the recorder computer.',
        icon: Icons.extension_outlined,
        loading: waiting,
        framed: false,
      );
    }
    final shown = [
      for (final plugin in plugins)
        if (_query.isEmpty ||
            '${plugin.name} ${plugin.detail}'.toLowerCase().contains(_query))
          plugin,
    ];
    final channel = widget.channel;
    return PluginSurface(
      head: PluginSearch(
        label: 'Search plugins',
        onChanged: (query) => setState(() => _query = query),
      ),
      child: shown.isEmpty
          ? const ConsoleStatus(
              label: 'No plugin with this name',
              icon: Icons.extension_outlined,
              framed: false,
            )
          : PluginList(
              count: shown.length,
              row: (context, index) {
                final plugin = shown[index];
                final name = PluginTitle(
                  title: plugin.name,
                  detail: plugin.detail,
                  role: ConsoleTextRole.controlLabel,
                );
                if (channel == null) return PluginRow(child: name);
                return Semantics(
                  button: true,
                  enabled: _adding == null,
                  label: 'Add ${plugin.name}, ${plugin.detail}',
                  excludeSemantics: true,
                  onTap: () => _add(channel, plugin),
                  child: PluginRow(
                    selected: identical(plugin, _adding),
                    onTap: () => _add(channel, plugin),
                    child: Row(
                      spacing: AppDesign.spaceMd,
                      children: [
                        Expanded(child: name),
                        Icon(
                          identical(plugin, _adding)
                              ? Icons.hourglass_empty
                              : Icons.add,
                          size: AppDesign.iconSize,
                        ),
                      ],
                    ),
                  ),
                );
              },
            ),
    );
  }

  Widget _failed(List<PluginScanFailure> files) => PluginSurface(
    child: PluginList(
      count: files.length,
      row: (context, index) {
        final file = files[index];
        return PluginRow(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              PluginTitle(
                title: file.name,
                detail: file.reason,
                role: ConsoleTextRole.controlLabel,
                tone: ConsoleTextTone.warning,
              ),
              if (file.path.isNotEmpty)
                ConsoleText(
                  file.path,
                  role: ConsoleTextRole.caption,
                  tone: ConsoleTextTone.muted,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
            ],
          ),
        );
      },
    ),
  );
}
