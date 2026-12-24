import 'dart:async';

import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:material_ui/material_ui.dart';

import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_folders.dart';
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

/// Where this system keeps its plugins.
String get _usualFolder => switch (defaultTargetPlatform) {
  TargetPlatform.windows => r'C:\Program Files\Common Files\VST3',
  TargetPlatform.macOS => '/Library/Audio/Plug-Ins/VST3',
  _ => '~/.vst3',
};

class _PluginCatalog extends StatefulWidget {
  final PluginStore store;
  final int? channel;
  final String? place;
  const _PluginCatalog({required this.store, this.channel, this.place});

  @override
  State<_PluginCatalog> createState() => _PluginCatalogState();
}

class _PluginCatalogState extends State<_PluginCatalog> {
  PluginStore get store => widget.store;
  List<PluginRef>? _plugins;
  String? _error;
  List<String> _words = const [];
  String? _maker;
  PluginRef? _adding;

  /// What the search had found when the list was read.
  int _found = 0;
  bool _reading = false;
  late bool _scanned = store.rack.scan.running;

  /// New ones come into the list in groups while a search goes on.
  static const _group = 10;

  @override
  void initState() {
    super.initState();
    store
      ..watch(this)
      ..addListener(_follow);
    _read();
  }

  @override
  void dispose() {
    store
      ..unwatch(this)
      ..removeListener(_follow);
    super.dispose();
  }

  void _follow() {
    final scan = store.rack.scan;
    if (_scanned && !scan.running || scan.found >= _found + _group) _read();
    _scanned = scan.running;
  }

  Future<void> _read() async {
    if (_reading) return;
    _reading = true;
    _found = store.rack.scan.found;
    try {
      final plugins = await store.catalog();
      if (!mounted) return;
      plugins.sort(
        (a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()),
      );
      setState(() {
        _error = null;
        _plugins = plugins;
      });
    } on PluginFailure catch (failure) {
      if (mounted) setState(() => _error = failure.message);
    } finally {
      _reading = false;
    }
    // The search may have ended meanwhile.
    if (mounted &&
        !store.rack.scan.running &&
        store.rack.scan.found != _found) {
      unawaited(_read());
    }
  }

  void _scan() => changePlugins(context, store.scan);

  Future<void> _add(PluginRef plugin) async {
    final channel = widget.channel;
    if (channel == null || _adding != null) return;
    setState(() => _adding = plugin);
    final done = await changePlugins(context, () => store.add(channel, plugin));
    if (!mounted) return;
    setState(() => _adding = null);
    if (done) Navigator.pop(context);
  }

  bool _matches(PluginRef plugin) {
    if (_maker != null && plugin.vendor != _maker) return false;
    final text = '${plugin.name} ${plugin.detail}'.toLowerCase();
    return _words.every(text.contains);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final scan = store.rack.scan;
      final folders = store.rack.folders;
      return PluginDialog(
        title: widget.channel == null ? 'Installed plugins' : 'Add plugin',
        note: PluginNote(
          warning: store.problem,
          detail: !scan.running
              ? widget.place
              : scan.total > 0
              ? 'Checking ${scan.done} of ${scan.total}'
              : 'Looking for plugins',
        ),
        busy: scan.running,
        icons: [
          ConsoleMoreKey(
            label: 'More for installed plugins',
            actions: [
              ConsoleMoreAction(
                'Look for plugins',
                Icons.refresh,
                (_) => _scan(),
                unavailableReason: scan.running
                    ? 'OpenFader is looking for plugins.'
                    : null,
              ),
              if (folders != null)
                ConsoleMoreAction(
                  'Folders',
                  Icons.folder_outlined,
                  (_) => showPluginFolders(context, store),
                ),
              if (scan.failed.isNotEmpty)
                ConsoleMoreAction(
                  'Failed files (${scan.failed.length})',
                  Icons.warning_amber_outlined,
                  (_) => showFailedPlugins(context, store),
                ),
            ],
          ),
        ],
        child: _body(scan),
      );
    },
  );

  Widget _body(PluginScan scan) {
    if (_error case final error?) {
      return ConsoleStatus(
        label: 'The list could not be read',
        detail: error,
        icon: Icons.warning_amber_outlined,
        framed: false,
        action: ConsoleKey(
          label: 'Try again',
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
      if (plugins == null || scan.running) {
        return ConsoleStatus(
          label: scan.running ? 'Looking for plugins' : 'Reading the list',
          detail: scan.running && scan.total > 0
              ? 'The first time takes a few minutes.'
              : null,
          icon: Icons.extension_outlined,
          loading: true,
          framed: false,
        );
      }
      return ConsoleStatus(
        label: 'No plugins found',
        detail:
            'OpenFader uses VST3 and CLAP plugins. They belong in '
            '$_usualFolder.',
        icon: Icons.extension_outlined,
        framed: false,
        action: Wrap(
          alignment: WrapAlignment.center,
          spacing: AppDesign.spaceSm,
          runSpacing: AppDesign.spaceSm,
          children: [
            ConsoleKey(label: 'Look again', onPressed: _scan),
            if (store.rack.folders != null)
              ConsoleKey(
                label: 'Add folder',
                onPressed: () => addPluginFolder(context, store),
              ),
            if (scan.failed.isNotEmpty)
              ConsoleKey(
                label: 'Failed files',
                onPressed: () => showFailedPlugins(context, store),
              ),
          ],
        ),
      );
    }
    final shown = [
      for (final plugin in plugins)
        if (_matches(plugin)) plugin,
    ];
    final makers = {
      for (final plugin in plugins)
        if (plugin.vendor.isNotEmpty) plugin.vendor,
    }.toList()..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
    final recent = [
      if (widget.channel != null && _words.isEmpty && _maker == null)
        for (final key in store.recent)
          ...plugins.where((plugin) => plugin.key == key),
    ];
    // A plugin, or the name of what follows.
    final rows = <Object>[
      if (recent.isNotEmpty) ...['Recent', ...recent, 'All'],
      ...shown,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        Row(
          spacing: AppDesign.spaceSm,
          children: [
            Expanded(
              child: PluginSearch(
                label: 'Search',
                autofocus: true,
                onChanged: (text) => setState(
                  () => _words = [
                    for (final word in text.split(' '))
                      if (word.isNotEmpty) word,
                  ],
                ),
                onSubmitted: () {
                  if (shown.length == 1) _add(shown.single);
                },
              ),
            ),
            if (makers.length > 1)
              Builder(
                builder: (anchor) => ConsoleKey(
                  label: _maker ?? 'All makers',
                  semanticLabel: 'Maker, ${_maker ?? 'all'}',
                  width: MediaQuery.textScalerOf(context)
                      .scale(AppDesign.compactSelectMaxWidth),
                  trailing: const ConsoleSelectArrow(),
                  onPressed: () => _chooseMaker(anchor, makers),
                ),
              ),
          ],
        ),
        Expanded(
          child: ConsoleSections(
            children: [
              Expanded(
                child: rows.isEmpty
                    ? const ConsoleStatus(
                        label: 'Nothing found',
                        icon: Icons.search,
                        framed: false,
                      )
                    : PluginList(
                        count: rows.length,
                        row: (context, index) => switch (rows[index]) {
                          final PluginRef plugin => _row(plugin),
                          final name => _heading('$name'),
                        },
                      ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Future<void> _chooseMaker(BuildContext anchor, List<String> makers) async {
    // Null closes the menu, so all makers are an empty name.
    final chosen = await showAnchoredMenu<String>(anchor, [
      for (final maker in ['', ...makers])
        PopupMenuItem(
          value: maker,
          child: Text(
            maker.isEmpty ? 'All makers' : maker,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (chosen == null || !mounted) return;
    setState(() => _maker = chosen.isEmpty ? null : chosen);
  }

  Widget _heading(String name) => Padding(
    padding: const EdgeInsets.fromLTRB(
      AppDesign.spaceMd,
      AppDesign.spaceMd,
      AppDesign.spaceMd,
      AppDesign.spaceXs,
    ),
    child: Semantics(
      header: true,
      child: ConsoleText(
        name,
        role: ConsoleTextRole.smallLabel,
        tone: ConsoleTextTone.muted,
      ),
    ),
  );

  Widget _row(PluginRef plugin) {
    final adds = widget.channel != null;
    final adding = plugin == _adding;
    final row = PluginRow(
      selected: adding,
      onTap: adds ? () => _add(plugin) : null,
      child: LayoutBuilder(
        builder: (context, box) => Row(
          spacing: AppDesign.spaceSm,
          children: [
            Expanded(
              child: ConsoleText(
                plugin.name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(maxWidth: box.maxWidth * .45),
              child: ConsoleText(
                adding ? 'Adding…' : plugin.detail,
                role: ConsoleTextRole.smallLabel,
                tone: ConsoleTextTone.muted,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
    );
    return !adds
        ? row
        : Semantics(
            button: true,
            enabled: _adding == null,
            label: 'Add ${plugin.name}, ${plugin.detail}',
            excludeSemantics: true,
            onTap: () => _add(plugin),
            child: row,
          );
  }
}
